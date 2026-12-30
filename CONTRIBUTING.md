# Contributing

Thanks for working on GAY Engine. This page is for changes to the engine, the prelude, the
editor, the browser build or the sample games. To make a game with the engine, start
with [docs/getting-started.md](docs/getting-started.md) instead.

## Setting up

```bash
sudo apt-get install -y libasound2-dev libudev-dev nasm   # Debian/Ubuntu; see docs/troubleshooting.md for others
cargo build --release
scripts/build-web.sh            # optional: the browser's wasm packages (a few minutes the first time)
```

`nasm` builds the video plugin's AV1 decoder (crates/gay-video), which `cargo xtask check`
tests; the engine itself builds without it ([docs/video.md](docs/video.md#builds)).

The [`justfile`](justfile) lists the development commands (`just` prints them). A short job
is the recipe's own command (copy it to run it without [just](https://github.com/casey/just));
a longer one is a script in `scripts/` or a task in `crates/xtask` (`cargo xtask check`).

Where things are:

| Path | What |
|---|---|
| `crates/gay/` | The desktop engine, the `gay` binary (window, input, audio, effects, online play, CLI) |
| `crates/gay-core/` | The game core, with no IO of its own (the `Platform`'s): one game's open, tick, requests and reload (`src/game/`), YS, input, scenes, the view tree, `fs` rules, saves, packs, capabilities, sandbox, notify and dialog queues; builds for wasm32 too |
| `crates/gay-shell/` | What decides when a game updates, for the window's loop and the browser page's: ticks, `update-again` and `wake-in` (`src/clock.rs`), and which updates wait for the screen's refresh (`src/refresh.rs`) |
| `crates/gay/src/app/` | The window and event loop (`gay run`, online play, recording) |
| `crates/gay/src/render/` | The renderer tests that open a game |
| `crates/gay/src/network/` | Online play over WebSocket/WebTransport (the client), rollback, `gay token` (the wire format and netcode are in gay-formats) |
| `crates/gay/src/packages/` | This build's licence and third-party notices (`gay licenses`; bundles get them through `gay_packages::Notices`) |
| `crates/gay-packages/` | Packages and plugins: `gay pkg`, registries, game packages kept at run time and their updates, `gay bundle`, the SBOM, the cache folder |
| `crates/gay-desktop/` | What owns an OS handle, behind the core's `Platform` (`os::Desktop`): window looks and cursors, the desk, audio, gamepads, keys, file dialogs, clipboard, notifications, crash reports, system fonts, the keychain, process sources; the cargo features audio/gamepad/clipboard/dialogs/keychain/notify are its |
| `crates/gay/src/tools/` | Developer commands that need the window or the headless host: bench, movie, the in-window devtools, editor commands (`edit --cmd`) |
| `crates/gay-devtools/` | The other developer commands: lint, LSP, fmt, doc, `gay test`, `gay script`, `gay server`, yarn, VFX strips; the editor's own `fs` operations (`pkg`, server app code) |
| `crates/gay-mcp/`, `crates/gay/src/mcp/` | `gay mcp`: the MCP server with its tools and session; the process its game runs in |
| `crates/gay/src/*.rs` | The effects host, launcher, sandbox storage |
| `crates/gay-core/prelude/*.ys` | The prelude every game gets, in name order; `crates/gay-core/src/driver.ys` runs the game |
| `crates/gay-ys-front` | The YS front end: YS to Clojure (a port of YAMLScript's compiler) |
| `crates/gay-ys` | The YS runtime games run on, native and wasm |
| `crates/gay-ys-host` | The engine-facing side of ysc (values, packing the view) |
| `crates/gay-formats` | Rules and formats with no I/O: the outside-input parsers (`load*.rs`, each fuzzed), versions, config keys, plugin and package manifests, the wire format, netcode, sign-in tokens, save slots, YAML out |
| `crates/gay-http` | The `http` effect: request checks, allow-lists, secrets, uploads, limits, answers and the request queue; sending with ureq is its `ureq` feature (the engine, web/engine and gay-server's `fetch` use it) |
| `crates/gay-render` | The renderer: draw commands (`draw/`) to wgpu (`gpu/`, WGSL in `gpu/shaders/`), meshes and rigs, fonts, atlases, GPU particles, hosted games' input |
| `crates/gay-physics` | Rigid-body physics (Rapier 2D and 3D), the same code on the desktop and in the browser |
| `editor/` | The scene editor, itself a GAY Engine game |
| `apps/` | What the project runs itself, so a mistake here reaches people: `sketch` (one main.ys beside its running game, web/sketch.html; also a GAY Engine game), `gaytekeeper` (the merge queue) and `gaymeroom` (one server for several games). What is there to read and copy goes in `examples/` |
| `web/` | The browser engine, studio, sketch and player pages ([web/README.md](web/README.md)) |
| `examples/games/` | Sample games, which double as tests |
| `crates/gay-server` | gay-server, which runs YS apps that answer HTTP ([docs/server.md](docs/server.md)) |
| `examples/server/` | Example gay-server apps, each with its own `test/`; some are deployed as public demos; `relay` is the multiplayer relay |
| `website/` | The project website, a gay-server app exported as static files |
| `crates/tree-sitter-ys` | A tree-sitter grammar for YS, for ast-grep (`sgconfig.yml`, `scripts/ast-grep.sh`) and editor highlighting; not part of the engine |
| `crates/xtask` | The repo's checks and release as a Rust program: `cargo xtask check`, `file-sizes`, `paths`, `comments`, `stale-comments`, `pr-size`, `licences`, `wasm-sizes`, `release` |
| `crates/gay/tests/` | The engine's Rust integration tests (their files are in `tests/`) |
| `tests/` | Test files: fonts and net fixtures; `tests/input/` has events and what each update makes of them, for both the desktop and the browser; `tests/server/` has the e2e tests of the example apps |
| `build/` | Build-script code shared by the engine, crates/gay-core and web/engine (prelude, notices, precompile) |
| `docs/` | Guides; `docs/prelude/` has one page per prelude module |

## Where a new plugin goes

The engine keeps a plugin (`plugins/<name>/`, or a native crate; [docs/plugins.md](docs/plugins.md))
when several kinds of game can use it, or when it reads a file format or talks to a service.
An editor plugin that imports one other tool's files goes in
[gay-plugins](https://github.com/Bogay/gay-plugins) instead, and the editor offers it to projects that
have such files ([docs/plugins.md](docs/plugins.md#editor-tools)). The Blender import is still here.
`structure` (bricks welded together that break under force) and `gesture` (recognising drawn
strokes) are this kind: neither is tied to one game's design.

A plugin whose rules make sense for one kind of play only goes in that game's own `plugins/`
in [gay-engine-examples](https://github.com/Bogay/gay-engine-examples), because its rules
follow that game's design. The planned `factory` plugin (belts and machines) is this kind.

- How many games use a plugin today is a hint, not the test. It moves into the engine when a
  second kind of game needs it.
- What such a game needs from the engine itself, such as faster batch drawing, is a change to
  the engine of its own, made here.

## The size of a pull request

`cargo xtask pr-size` prints how many lines of code a branch gives to read. It counts added and
changed lines, a changed line once, with the comments in them. It prints tests, docs, data, vendored
and generated files, and moved and removed lines too, but doesn't count them.

- Work that looks larger than 800 lines is planned as several pull requests before it starts.
- Over 800 lines, think about splitting it into stacked pull requests.
- Over 1,500, the pull request says why it isn't split and in which order to read it.

It is a guideline and fails no check. A split that leaves a part nobody can judge on its own is
worse than one large pull request.

## Before you push

```bash
cargo xtask check            # build, Rust tests (every game's and the editor's tests too), web unit tests and types
cargo xtask check --full     # also each crate built alone, clippy, fuzzing and the browser e2e tests
```

`cargo xtask check` (`just check`; the code is in `crates/xtask`) prints one line per step and exits non-zero if any failed; logs go to
`out/check/`. Steps that need something missing (node, Playwright, chromedriver) say `skip`. The
full run takes about 12 minutes in a cloud container; run it before a merge.
`--full --part NAME` runs only one part of it: `rust`, `fuzz`, `web`, `crates-1` or `crates-2`
(several with commas). CI runs the parts side by side, a job each, and together they are the
whole check: `crates/xtask/src/parts.rs` says which step is in which part, and a new step that
isn't placed there runs with `web`.

On CI nothing is skipped quietly. The workflows set `GAY_CI=1` and install every
prerequisite (`scripts/ci-setup.sh`); under `GAY_CI` a test or step that misses one fails
instead of skipping, unless `scripts/ci-skips.txt` lists its ID with why CI can't have it.
The last step, `skips`, lists every skip in `out/check/skips.tsv` (and on the run's
summary page), and fails when more Rust tests are `#[ignore]`d than the list's `ignored`
line allows.

Its first step, `cargo xtask file-sizes`, keeps code files under 1500 lines. The bigger
ones are listed in `scripts/file-sizes.txt`. Most are waiting to be split: new code goes in a
new file (a small fix may raise a number by a few lines, said in the pull request), and
after you split one by topic (a folder module in Rust, another numbered file in the prelude), run
`cargo xtask file-sizes --update`. A few are exceptions with a reason on their line (one
parser, say); their number may go up when the pull request says why.

The next, `cargo xtask paths`, fails on a comment or a doc that names a file or folder that isn't
there. Write a path from the repo's root (`crates/gay-render/src/mesh.rs`), or from the crate or
plugin that the text is in. A path that is only an example goes in `scripts/made-up-paths.txt`.
In a doc comment, link a Rust item (``[`Mesh`]``), which rustdoc checks, and not its file.

Its `comments` step (`cargo xtask comments`) fails on a `TODO` or `workaround` in a comment that
doesn't name its issue, on a lint switched off without a reason, and on more than 8 lines of comment
in front of a Rust function or type (AGENTS.md, "Comments"). `scripts/comments.txt` lists what was
there before; after you shorten a comment or drop an `allow`, run `cargo xtask comments --update`.
`cargo xtask stale-comments` is no step of the check: it lists the comments to read again because the
code under them changed.

Its `licences` step (`cargo xtask licences`, needs cargo-deny) fails on a crate whose licence isn't in
`deny.toml`, in any `Cargo.lock` of the repo. Pick another crate, or ask before allowing a new licence
([docs/notices.md](docs/notices.md#licences-we-accept)).

Its `docs` step builds the Rust documentation and fails on any warning. A doc comment links only
to what is in scope (``[`run()`]`` when a macro or module has the name too), a public item's
comment names a private one in plain backticks, and `<name>` or `x[0]` goes in backticks as well.
A usage text of several lines goes between ` ```text ` fences.

Its `wasm-sizes` step (`cargo xtask wasm-sizes`) keeps the browser's wasm packages under the
gzipped sizes in `scripts/wasm-sizes.txt`. A change that needs more raises the number and says
why, with the sizes before and after.

Its `wasm-plugins` step (`scripts/wasm-plugins.sh --check`) builds the WebAssembly plugins kept in
git (`terra.wasm`, `conflict.wasm`) from their `plugin-src/` again and fails when a byte differs.
After a change to a source, or to `crates/gay-guest-abi`, run `scripts/wasm-plugins.sh` and commit
the modules. The script names the one Rust version they are built with.

Then look at the change working, not only the tests: `gay shot` for pixels without a
display, a window under `xvfb-run` on a machine without one, or the browser through
`python3 web/serve.py`. Agents working in this repo use the `/verify` skill
(`.claude/skills/verify/SKILL.md`), which does both steps.

## Tests

- `cargo test` runs the Rust tests and every game's `tests/*.ys`.
- `gay test examples/games/<name>` runs one game's tests; see [docs/testing.md](docs/testing.md).
  `gay test editor` runs the editor's.
- Some tests compare with files in `crates/gay/src/testdata/`; `GAY_ENGINE_WRITE_TESTDATA=1 cargo test`
  rewrites them when a change is intended. Look at the diff before committing it.
- A test that needs something a machine may lack (a GPU adapter, Xvfb, ffmpeg, a built
  `web/engine/pkg`, wrangler) skips with `gay_test_skip::skip("ID", "why")` in Rust
  (`crates/gay-test-skip`, a dev-dependency) or `skip('ID', 'why')` from `web/test-skip.mjs`
  in the node tests, never with a bare return: locally it prints `SKIP ID: why` and
  passes, under CI it fails unless `scripts/ci-skips.txt` lists ID.
- A Rust test writes its files under `gay_test_tmp::dir()` (`crates/gay-test-tmp`, a dev-dependency),
  not `std::env::temp_dir()`: the folder goes away when the test program ends, also after a failed
  test. The check's `temp-files` step fails when the Rust tests leave anything else behind.
- `just perf --against OTHER/gay` checks for slowdowns against another build of the engine; see
  [docs/performance.md](docs/performance.md#regression-check).

## Changelog, versions and formats

- Add a file to [changelog.d/](changelog.d/README.md) for every change a game author could
  notice: new API, changed behaviour, new commands, fixes they would see. Mark breaking changes
  **Breaking**, with what to change. The release puts them in [CHANGELOG.md](CHANGELOG.md); a
  pull request doesn't edit that file, so pull requests don't conflict there.
- [docs/stability.md](docs/stability.md) says what is public and what each version
  promises. Before 1.0, a game made for `0.1.x` must keep working on every later `0.1.x`;
  breaking changes wait for `0.2.0`.
- Changing a file format (scenes, prefabs, recordings, saves) follows
  [Making a format change](docs/stability.md#making-a-format-change-for-engine-developers).

## Making a release (maintainers)

Before a minor release (and after a big refactor merges), review code quality: duplicate
helpers, stale comments, oversized files, inconsistent patterns. `just duplicate-code` lists the
code that looks written twice, what saves most first; it only lists, so read each place and decide
whether one helper is better. Fix what the review finds in small pull requests, then prepare the
release.

`cargo xtask release` (`just release`) prepares a release commit on the current branch. It
never tags or pushes.

```bash
cargo xtask release minor --dry-run   # the plan and every file diff; changes nothing
cargo xtask release minor             # or patch, major, or a number like 0.2.0
```

In order, it stops early on a clean-tree, tag or CHANGELOG problem, builds the wasm
packages (so the browser tests run) and runs `cargo xtask check --full`, moves the
entries in `changelog.d/` (deleting the files) and under `Unreleased` (leaving it empty) to
`## <version> (<date>)`, sets
every in-repo package version (each `Cargo.toml` and its `Cargo.lock` entries,
`ENGINE_VERSION` in `web/engine.js`), builds the engine and the
studio bundle in `out/artifact/`, regenerates `notices.yaml` (`just notices`: the third-party
license list every build and bundle ships; it goes in the release commit when it changed), checks
`gay --version`, and commits
`Release <version>`. Then push it to `release/v<version>` and open the pull request
`Release <version>`: merging it publishes the release (see below). `--skip-checks`, `--no-build`, `--no-commit` and `--date` cover reruns; if a
step after the edits fails, it prints the `git checkout` that starts over. A full run
takes about 30 minutes in a cloud container.
File format numbers (`FILE_FORMAT`, `RECORDING_FORMAT`) change only with a format change,
never with a release.

The website's home page shows the newest post in `website/content/blog/`. For a release,
add `website/content/blog/<version with dashes>.md` (front matter `title`, `date`, `summary`;
see the others) with the highlights and a link to the CHANGELOG section, in the release
pull request or right after it.

### From GitHub Actions

Two workflows make a release: **Release: prepare** (`.github/workflows/release-prepare.yml`),
which you start by hand, and **Release: publish** (`.github/workflows/release-publish.yml`),
which starts by itself when the release pull request is merged.

1. Actions > Release: prepare > Run workflow, with `version: minor` (or `patch`, `major`,
   `0.3.0`), runs `cargo xtask check --full --crate-tests` on `main` in five parallel jobs
   (`.github/workflows/full-check.yml`) and `cargo xtask release --skip-checks` on the same
   commit beside them. When all of it passed, it pushes the `Release <version>` commit to
   `release/v<version>` and opens the pull request `Release <version>`; when anything failed,
   it pushes nothing. `date` is the
   CHANGELOG's date when the release comes out on another day than today; `skip_checks` leaves
   out the check's jobs (each one's logs are kept as a `check-logs-<part>` artifact); `dry_run` only shows the plan.
   It then runs `gay bench` (`just perf`) on the release commit against the last release, as a report only: a slower case
   doesn't stop the release. The run's summary page shows how long each `xtask release` and
   `xtask check` step took, slowest first, and the benchmark table. Locally, the step times are
   in `out/release/timings.tsv` and `out/check/timings.tsv`.
   Opening the pull request needs Settings > Actions > General > "Allow GitHub Actions to
   create and approve pull requests"; without it the run pushes the branch and links the page
   that opens one (title it `Release <version>`, or merging it won't publish).
2. Read the pull request and merge it. **Merging it publishes the release**: Release: publish
   builds `gay-engine` for Linux x86_64, macOS (Apple silicon) and Windows x86_64 with the
   example games, and the browser studio bundle, tags the checked `Release <version>` commit
   `v<version>` (annotated), and makes a GitHub Release with those files, `SHA256SUMS` and the version's
   CHANGELOG section as its notes. Before the tag it makes a build attestation for every one
   of those files (`actions/attest`, no key to keep; [how to check
   one](docs/getting-started.md#checking-a-download)); a `dry_run` leaves that out. It also attaches `gay-engine-web-pkg-<version>.tar.gz`
   (web/engine/pkg) and its `.sha256`: `gay bundle --web` downloads it
   for engines without a checkout, so check the release lists both files (without them that
   engine's web export fails).
   Before the tag it also builds gay-server's image from the gay-server download and tries it
   (`scripts/server-image.sh`, in a `dry_run` too); after the release it pushes that image to
   `ghcr.io/bogay/gay-server`. GitHub makes a new image private: after the first push, open the
   package's settings on GitHub and make it public. If only the push fails, re-run the failed job.
   A release made with `draft` pushes no image. After you publish the draft, push it by hand: get the
   run's `gay-server-image` artifact, `docker load -i gay-server-image.tar.gz`, log in to ghcr.io, and
   run `scripts/server-image.sh --push <version> gay-server:<version> ghcr.io/bogay/gay-server`.

   **The release is the commit the checks passed on.** Release: prepare makes the
   `Release <version>` commit on top of the `main` it checked and pushes it to both
   `release/v<version>` and `checked/v<version>`. Publish tags the one on
   `checked/v<version>`, not the squash commit the merge makes on `main`, so whatever merged
   into `main` meanwhile stays out of the release and goes in the next one; then it deletes
   `checked/v<version>`. The tag sits beside `main`'s history, not in it; `main` gets the same
   release changes through the squash commit.
   If `main` moved on and the pull request is behind or conflicts, run
   `cargo xtask release-rebase` (`just release-rebase`) on `release/v<version>` and
   force-push it (it prints the command). It makes the release commit again on top of
   `main`, keeps the release's CHANGELOG section as it is and the entries `main` added
   (under `Unreleased` or in `changelog.d/`), and leaves any other conflict for you. That doesn't change what is
   released; to change the release itself, prepare it again.

   Only the release pull request publishes. Release: publish runs on every pull request
   merged into `main`, but its `plan` job is skipped unless the pull request comes from this
   repository's `release/v*` branch with a title starting `Release `, and it stops unless the
   branch is `release/v<version>` and the title `Release <version>` for the version in the
   release commit's `Cargo.toml`, `checked/v<version>` is `Release <version>` made on a
   commit of `main`, with a `## <version>` CHANGELOG section, the merged commit is on `main`
   at the same version, `v<version>` doesn't tag another commit, and no `v<version>` release
   exists.
   So don't reuse a `release/v*` branch or a `Release ...` title for anything else.

Release: publish can also be started by hand (Actions > Release: publish > Run workflow):
`ref` (default `main`; any branch, tag or commit) picks the commit, as it is, whose
`Cargo.toml` version is the release's: for a prepared release, `checked/v<version>` (the
pull request's branch may have been rebased since the checks). Use it to retry a publish that failed (a rerun keeps an existing
tag on the same commit), to tag a release commit made another way, or with `dry_run`, which
builds everything without tagging; `draft` makes the release a draft.

## Errors

Pick the style by who reads the error.

- **A game author or player, in YS** (a bad draw command, config key, scene file or effect
  request): a `Result<_, String>` inside the crate, and a message in the answer. An effect
  that can fail answers `{"ok" false "error" "..."}` instead of raising, so the game can
  branch on it (`crates/gay-core/src/plugin_sources.rs`, `crates/gay-http`). Draw commands and
  config parsing return `Err(String)` and the engine shows the text
  (`crates/gay-render/src/draw/shapes.rs`, `crates/gay-formats/src/package.rs`).
- **A Rust caller in another crate** (a library's public API): a `thiserror` enum or struct
  that callers can match on (`crates/gay-ys/src/lib.rs`, `crates/gay-formats/src/wire.rs`).
  This is the default for a new public function that another crate calls. Return a `String` only
  when the text goes straight to the game's author as it is, such as what is wrong with a config
  key or a draw command.
- **A CLI user** (the `gay` binary, `xtask`, and set-up code such as GPU or window start-up
  that only Rust sees): `anyhow`, with `.context("what was being done")`
  (`crates/gay/src`, `Gpu::new` in `crates/gay-render/src/gpu/mod.rs`). A new public function of a
  library crate does not return `anyhow::Result` unless it is start-up or file work that
  only the binary calls.

Errors change type at the boundary where the reader changes. A `thiserror` error becomes its
`Display` text (a `String`) where it enters YS, and becomes `anyhow` with `?` where a binary
calls it. Do not turn a `String` back into a typed error.

A message says what was asked and why it failed, and names the file, key or command:
`exports: {p} should be a path in the plugin, like buttons/** or click`. Start with the
name of the thing (a file, key or command) or a lowercase phrase, with no full stop. Where a
fix is short, give it. Input from a game, a save, a package or the network never panics:
return the error, and use `unwrap` or `expect` only for what the code itself guarantees.

Existing code moves to this convention only when you touch it for another reason. Do not
send a pull request that only renames error types.

## Docs

- Pages in `docs/` follow the writing guide in [AGENTS.md](AGENTS.md#writing-docs) (page
  shape, examples, reference tables, wording).
- A new prelude function gets a `#` comment above its definition (`gay doc` turns
  them into the HTML reference; see [docs/doc-comments.md](docs/doc-comments.md)) and a
  line in its module's page in `docs/prelude/`.
- New commands go in docs/commands.md; effects, draw commands, input fields and config keys in
  docs/game-api.md's tables (tests check the config keys and effects).
- Keep [docs/getting-started.md](docs/getting-started.md) working: when a change touches
  something it uses, run its steps again (each step's code is a whole `main.ys` or a
  piece of one).

## Pull requests

- One topic per pull request, with a title like the history's: `Area: what changed (#issue)`,
  for example `Editor: terrain setup in the Assets tool`.
- Say how you checked it: the `xtask check` result and what you looked at (a shot, a window, the
  browser).
- The **Checks** workflow (`.github/workflows/ci.yml`) runs `cargo xtask check` on every pull
  request and push to main, and the **Full checks** workflow (`.github/workflows/nightly.yml`)
  runs `cargo xtask check --full` every night in parallel jobs (and from Actions > Full checks >
  Run workflow). Their summary pages have the step times; the logs are kept as the `check-logs`
  artifact when Checks fails, and as `check-logs-<part>` from every full run. The nightly and
  hand-started runs, and a pull request
  with the `examples` label, also check every game and app of
  [gay-engine-examples](https://github.com/Bogay/gay-engine-examples) against the change
  (`scripts/examples-check.ys`, `just examples-check`: `gay test`, `gay lint`, a headless
  shot, and its shaders compiled by Chrome each). A failure there may mean the example needs updating to a changed API, not
  that the engine broke; the summary names the game and the check.
- The nightly run also fails when `notices.yaml` is stale (`just notices` makes it again).
- The nightly run also plays every game of both repositories for 30 seconds on random input
  (`scripts/games-fuzz.ys`, `just games-fuzz`), with another seed each night. It fails when
  [`gay fuzz`](docs/testing.md#random-input-gay-fuzz) finds a problem; its `games-fuzz` artifact has
  the recordings, which play back with `gay replay`. A problem that has to wait goes in
  `scripts/games-fuzz-known.txt`, so it doesn't fail every night.
- The nightly run also compares the VM with Babashka on random programs for ten minutes
  (`scripts/babashka-compare.sh`, `just babashka`). When an answer differs, its log has the shortest
  programs, and [`crates/gay-ys/examples/babashka/README.md`](crates/gay-ys/examples/babashka/README.md)
  says what to do.
- The **Pictures** workflow (`.github/workflows/pictures.yml`, `just pictures`) draws every
  example in Chrome with WebGPU each night. It fails when a game stops with an error or draws
  one flat colour where the desktop draws a picture, and its `pictures` artifact shows what
  changed since the run before side by side; a change there is for someone to look at, not a
  failure.
  It also measures the most memory each game takes on WebGL2: over the game's limit is a failure,
  near it or much more than the run before is reported.
- The **Performance** workflow (`.github/workflows/perf.yml`, `just perf-metrics`) counts what three
  heavy scenes cost each night against the last release's engine. A scene that got slower is a
  warning on its summary page ([Numbers every night](docs/performance.md#numbers-every-night)).
- By contributing you agree that your work is released under the project's
  [MIT License](LICENSE).
