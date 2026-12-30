# AGENTS.md

Notes for coding agents working on this repo. GAY Engine runs games written in YAMLScript
(`examples/games/<name>/main.ys`) with a Rust engine (winit + wgpu). README.md is the short overview for
people; the details live in `docs/`. CONTRIBUTING.md has the repo layout and the rules for a change.

## Where things are documented

- The game API (`config`, `init`, `update` input and effects, `view` draw commands, scene files,
  plugins, the prelude list): docs/game-api.md. Drawing details: docs/drawing.md; 3D: docs/3d.md;
  physics: docs/physics.md.
- Every `gay` command and option, dev tools, the browser pages: docs/commands.md.
  Bundles: docs/sharing.md; a scene as one cartridge file (the editor's cartridge plugin): docs/cartridges.md. Licences and notices: docs/notices.md.
- How ysc runs YS and the YAMLScript traps: docs/yamlscript.md (and crates/gay-ys/README.md).
- The sample games: docs/games.md. Limits: docs/known-limits.md.
- Command-line tools in YS (`gay script FILE.ys`): docs/scripts.md.
- Searching and rewriting `.ys` files by syntax (`scripts/ast-grep.sh run -l ys -p 'f($$$A)' -r 'g($$$A)'`):
  crates/tree-sitter-ys/README.md.
- Driving the scene editor without a window: `gay edit <dir> --cmd CMDS` (docs/editor.md,
  "Commands for agents and scripts"). Playing a game over MCP: `gay mcp <dir>` (docs/mcp.md).

Tests read some docs, so keep them in step with the code:
- docs/game-api.md's `config()` block lists every key in `crates/gay-formats/src/config_keys.rs`.
- docs/game-api.md's effects table (`| Effect | Meaning |`) lists every effect in
  `crates/gay-ys-host/src/effects.rs` (checked in `crates/gay-devtools/src/lint.rs`).
- docs/game-api.md and docs/stability.md name every capability in `crates/gay-core/src/capabilities.rs`.
- docs/lint.md has a row for every lint rule.
- docs/mcp.md has a row for every tool of `gay mcp`, with its arguments (`crates/gay-mcp/src/tools.rs`).

## Writing docs

Pages in `docs/` follow one shape and one voice. Match this when you write or change a page.

**Page shape**
- Title: `# Topic` in sentence case (`# Sharing a game`). A page about one prelude module or
  plugin is `# name: what it does` (`# hex: hexagonal grids`), with its source linked in the
  first paragraph (``[`plugins/hex/`](../../plugins/hex/)``), not in the title.
- First paragraph: what it is for and when a game wants it, in two or three sentences. Then a
  short example that works, before any reference.
- A plugin page then says how to turn it on in `## Using it` (`requires: [name]`).
- Then task sections (`## Saving a slot`), then the reference. Name a
  section by what the reader does or gets, not by kind (`## Picking a mesh`, not `## Notes`).
- These sections keep one name everywhere: `## Using it` (first), and last, in this order,
  `## In the browser`, `## Cost` (time and memory; not "Speed" or "Performance"),
  `## Limits` (what it doesn't do; not "Not yet" or "Notes") and `## Tests`.

**Examples**
- YS code is fenced ` ```yaml `, shell commands ` ```bash `, output and file trees
  ` ```text `. Never leave a fence without a language.
- An example is a whole `main.ys` or a piece of one that runs as shown: give `config()` when
  it needs `requires:`, and use real prelude names and the game API's keys.
- Keep it short: one idea each, about 5 to 20 lines. Point to a sample game
  (`examples/games/<name>`) for the full thing.

**Reference**
- The reference is `## Functions` (`## Keys` or `## Commands` when it lists no functions), and
  functions, keys and options in it go in tables: `| Function | What it does |` with the call as
  `` `name(a b opt=nil)` ``, `| Key | Default | Meaning |` for maps and commands. One or two
  sentences a row; say what it returns. What needs more goes in a section after the table.
- A page about a plugin has no table of functions: the plugin's doc comments say what each one does
  and returns, and the website's API reference is made from them (docs/doc-comments.md). Its
  `## Functions` links there (`https://gay-engine-website.bogay.workers.dev/doc/<plugin>/`), and the
  page names a function where a task needs it. Tables of keys and options stay, and so does one for
  functions the reference doesn't read (a plugin's `server/`). The website's reference comes from the
  latest release, so a new plugin keeps its table until it is in one.
- A list of steps is numbered; a list of facts is bulleted, each bullet a full sentence.

**Wording**
- Plain, short sentences in the present tense. Say what the engine does: "`timers-tick`
  counts every timer down", not "will count" or "can be used to count".
- British spelling in prose (colour, centre, licence, grey, behaviour); code, keys and names
  keep theirs (`"color"`, `center`).
- Talk to the game's author as "you" only for what they do ("you name it in `requires:`");
  describe the engine in the third person. No "simply", "just", "easily", "e.g." or "Note:";
  write the note as a sentence where it belongs.
- Name things as the code does: commands as `gay shot`, functions with their arguments the
  first time, files as paths from the repo root (`crates/gay-render/src/mesh.rs`;
  `cargo xtask paths`, a step of the check, fails on one that isn't there).
- Wrap lines at about 100 characters (tables and links may run longer).
- Link the page that explains a term the first time the page uses it. A renamed heading
  changes its anchor: fix the links to it (`gay-server export website --strict-anchors`
  in `cargo xtask check` fails on a missing one).

## Changelog

A change a game author could notice gets a file in `changelog.d/` (`<name>.<kind>.md`, kind
`breaking`, `feature` or `fix`; changelog.d/README.md), not an edit to CHANGELOG.md:
`cargo xtask release` moves the files into CHANGELOG.md, so pull requests don't conflict there.

## Code rules

- Keep the engine core thin. A new feature goes in a plugin (docs/plugins.md) when it
  can; change the core only for what a plugin can't do.
- A new plugin goes in the engine when more than one kind of game can use it, or it reads
  a format or talks to a service; an editor plugin that imports one other tool's files goes in
  Bogay/gay-plugins; one game's rules stay in that game's own `plugins/` in
  gay-engine-examples (CONTRIBUTING.md, "Where a new plugin goes").
- Keep interfaces narrow and modules deep: a few arguments in front, the work hidden behind them.
  More than seven arguments (clippy's `too_many_arguments`) often means that the caller knows too
  much. Merge or hide some; a struct made only to carry them gets past the lint and narrows nothing.
- Keep pull requests small enough to review: plan work over 800 lines of code as several, and over
  1,500 say why it isn't split and in which order to read it. `cargo xtask pr-size` counts
  (CONTRIBUTING.md, "The size of a pull request").
- When YS or the engine surprises you, or you are about to write a workaround, read the `/quirk` skill
  (`.claude/skills/quirk/SKILL.md`) first.
- Before each minor release, and after a big refactor merges (a crate split, a replaced subsystem),
  review code quality: duplicate helpers (`just duplicate-code` lists candidates), stale comments,
  oversized files, inconsistent patterns. Fix what it finds in small pull requests before the
  release is prepared (CONTRIBUTING.md, "Making a release").

## Merging

GAYtekeeper, the merge queue, merges this repo's pull requests (apps/gaytekeeper/README.md).

- After its review, an independent pull request is merged by the comment `gaytekeeper r+`, never by hand.
- Stacked pull requests are merged by hand, and only while nothing is in the queue: when main moves,
  the queue starts its test again.
- A release's pull request is merged by hand too, by a person: merging it publishes the release
  (CONTRIBUTING.md, "Making a release").

## Comments

A comment says what the code can't: the reason, the limit, the trap, what the caller must keep
true. It doesn't say the code again, and it doesn't excuse it. When a comment would explain why a
detour is all right, fix what makes the detour needed instead. `cargo xtask comments`, a step of the
check, holds three rules:

- A comment with `TODO`, `FIXME`, `hack`, `workaround` or the like names its issue right after the
  word: TODO(#42), or workaround(gfx-rs/wgpu#42) for another project's. Fix the cause or open the issue.
- A lint switched off has a reason: `#[expect(clippy::..., reason = "...")]`. How many `allow`s a file
  has is in `scripts/comments.txt`, and that number only goes down.
- The comment in front of a Rust function or type is at most 8 lines. What needs more goes at the
  file's head or in `docs/`. The longer ones from before are in `scripts/comments.txt`. YS doc comments
  have no limit: the API reference is made from them.

A comment that is no longer true does the most harm, and no check finds it. `cargo xtask
stale-comments` lists the functions whose code changed while the comment in front didn't: read each
one before a push, and again when you review a pull request. Correct what is wrong, and delete what
isn't needed.

## Games run in the browser too

The browser page runs the same engine crates as the desktop, so a change to the engine is a change
to both, also when nothing under `web/` is touched.

- Work out how a new feature behaves in the browser while designing it. It may be missing there or
  smaller than on the desktop; its page in `docs/` then says so under `## In the browser`.
- Put a rule in a Rust crate that both compile (`crates/gay-core`, `crates/gay-shell`,
  `crates/gay-formats`). The JavaScript in `web/` only does the browser's IO.
- After a change to behaviour that both share, run `node web/parity.test.mjs`: it plays recordings in
  the browser's module and on the desktop and compares the states. It needs `cargo build --release`
  and `scripts/build-web.sh engine`, and skips itself without them.

`web/AGENTS.md` says how to build, drive and test the pages; `web/README.md` how they work.

## Setup

- Games run on ysc, the engine's own YS runtime (crates/gay-ys), and nothing else (0.3.0 removed libys;
  0.2.0 was the last release with `--runtime libys`). Nothing in the repo uses libys any more.
- In cloud sessions the environment setup script installs the packages below and pre-builds.

## Build and test

The `justfile` is the front door: `just` lists every recipe (build, check, run, shot, web, serve, artifact,
perf, soak, ...). A short job is the recipe itself (read it in the justfile to run it without
just); a longer one is a script in `scripts/` that its recipe calls.

```bash
cargo build --release   # just build
cargo test              # just test
cargo xtask check       # just check (crates/xtask): everything before a push: build, Rust, web unit and game tests (--full for all)
scripts/soak.py         # just soak: about an hour: games and the relay keep running, memory stays flat (see docs/performance.md)
cargo xtask fuzz        # just fuzz: cargo-fuzz (nightly) on every kind of outside input; a crash found becomes a test (fuzz/README.md)
just kani               # Kani proofs beside the code (`#[cfg(kani)] mod proofs`); just miri: Miri on ysc's unsafe code
```

The `/verify` skill (`.claude/skills/verify/SKILL.md`) runs `cargo xtask check` and then shows the change
working (headless shot, Xvfb window or browser). Use it before opening or merging a PR.

Outside input (files, saves, messages, answers, assets, package archives) is parsed only in `crates/gay-formats/src/load.rs` (with its submodules in `load/`),
`crates/gay-formats/src/load_media.rs` (with its submodules in `load_media/`) and `crates/gay-formats/src/load_archive.rs`: each kind is an `InputKind` with a fuzz case in `crates/fuzz-cases`, and
clippy.toml disallows the raw parsers anywhere else (fuzz/README.md, "Adding a kind of input").
Those files, all of gay-formats and gay-ys's reader can't panic: clippy denies `unwrap`, `expect`, `x[i]`,
slicing and `panic!` there outside tests. Return an error, or use `get`, `strip_prefix`, `split_at` on a place
just found; `#[expect(clippy::..., reason = "...")]` is for a place that can't fail for a reason you can write down.

## Running in a sandbox (nono)

On Linux with [nono](https://github.com/nolabs-ai/nono) installed, two profiles limit what a program can
reach. docs/nono.md has the full commands and what they don't stop; read it before you use one.

- `nono/gay-dev.jsonc` is for working in this repo: only the checkout is writable, and the network is
  crates.io and GitHub. Use a clone, not a linked worktree. `cargo xtask check` passes under it with the
  command given there; with `--allow-gpu` the server tests fail.
- `nono/gay-play.jsonc` is for running a game from someone else: its folder is read-only except `saves/`,
  with no network. Use it, with the command there as written, for any game that isn't from this
  project, above all one that brings its own programs (process sources).

Code written in the sandbox still runs with full rights when it is built, tested or used with git outside it.

## Running games without a GPU or display (cloud containers)

The container has no GPU and no display:
- `mesa-vulkan-drivers` (lavapipe) gives wgpu a software Vulkan adapter. Without it you get "no GPU adapter found".
- `xvfb` gives windowed mode a virtual X display.
- `libudev-dev` is needed to build the default `gamepad` feature (gilrs). There are no gamepads in the container; games still see `"pads": []`.
- `gnome-keyring` and `libsecret-tools` let `scripts/keychain-test.sh` (in `xtask check --full`) test the secret effect's OS keychain in a private D-Bus session; without them it is skipped (and fails under CI, `GAY_CI`: CONTRIBUTING.md, "Before you push"). No new build dependency: the Secret Service store is pure Rust (zbus).
- `nasm` builds the video plugin's AV1 decoder (rav1d's x86 assembly; crates/gay-video, `--features video`), which `cargo xtask check` tests. The default engine build doesn't need it.
- `libasound2-dev` (ALSA headers) is needed to build the default `audio` feature (rodio). Without it, build with `--no-default-features`. There is no sound card, so `run` falls back to logging `[sound] name`; to capture real output, point ALSA's default PCM at a file (`pcm.!default { type file; slave.pcm "null"; file "/abs/path/audio.raw"; format "raw" }` in `~/.asoundrc`).

Headless rendering (no display needed) is the quickest way to check pixels:

```bash
./target/release/gay shot examples/games/pong --out out/pong.png --ticks 30
```

To run a game in a window, start it under Xvfb. You can drive it with `xdotool` and capture it with ImageMagick's `import`:

```bash
xvfb-run -a -s "-screen 0 1280x720x24" bash -c '
  timeout 10 ./target/release/gay run examples/games/delve &
  sleep 5
  xdotool key Right; sleep 1
  import -window root out/delve.png
  wait'
```

`out/` is gitignored, so it is safe to put screenshots there.
