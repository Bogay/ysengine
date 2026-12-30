---
name: verify
description: Check a GAY Engine change before a push, PR or merge. Runs cargo xtask check (build, Rust, web and game tests), then shows the change working in a headless shot, a window under Xvfb or the browser, and reports what passed, failed or was skipped.
---

# /verify

Use this after changing the engine, the prelude, a game, the editor or `web/`, before you
push, open a PR, or say a change works. Arguments: `--full` for the full check (use it in
review threads and before a merge), or a game folder to look at, such as `examples/games/pong`.

## 1. Setup (once per container)

```bash
dpkg -s libasound2-dev libudev-dev >/dev/null 2>&1 || apt-get install -y libasound2-dev libudev-dev
```

Without the two packages the build fails in `alsa-sys` or `libudev-sys`.

## 2. Run the checks

```bash
cargo xtask check           # build, cargo test (every game's tests too), web unit tests
cargo xtask check --full    # also debug-checked Rust tests, each crate built alone, clippy, the
                           # parse guard, 30 s of fuzzing per input kind, Kani proofs,
                           # Miri, browser e2e
```

- The first step, `file-sizes`, fails when a code file goes over 1500 lines or a file in
  `scripts/file-sizes.txt` grows past its number. Usually the answer is to move the new
  code, or the part of the file it belongs with, into a file of its own (a folder module
  such as `crates/gay-render/src/gpu/` in Rust, another numbered file in `crates/gay-core/prelude/`), then run
  `cargo xtask file-sizes --update` so the list shrinks. A file that is one thing and reads
  better whole (a parser's state machine) can be an exception instead: its line in the
  list has a reason (`LINES PATH  # why`), and its number may go up when the pull request
  says why. A line without a reason is a file waiting to be split: a small fix may raise
  its number by a few lines (say so in the PR), but a feature goes in a new file.
- The `comments` step fails on a `TODO` or `workaround` without its issue, a lint switched off without
  a reason, or a comment over 8 lines in front of a Rust function or type (AGENTS.md, "Comments").
  Fix the cause rather than word the comment around the check.
- When the change adds a new file, put it where its neighbours by topic are, not at the
  top of `crates/gay/src/` or `web/`; and keep new features out of the engine core when a
  plugin (`plugins/`, `crates/gay-*`) can carry them.
- Run it in the background (it takes 6 to 12 minutes, most of it `cargo test`) and keep
  working on steps 3 to 5 while it runs.
- Without `--full`, a change under `crates/`, `build/` or `editor/` still runs every game's tests,
  because the prelude and the driver are shared. A change to one game runs only that game's.
- Logs are in `out/check/<step>.log`. On a failure, read the log, fix the cause and run
  again. Never skip, delete or weaken a test to get green.
- The fuzz step needs nightly Rust and cargo-fuzz (`cargo xtask fuzz` installs both, about 5
  minutes); it is `skip` without them. When it fails, the input is in
  `fuzz/regressions/<target>/`: fix the bug and commit the file (fuzz/README.md). When the
  change adds a file format, message or answer the engine reads, the parse guard and
  `cargo test -p gay-fuzz-cases` say what it still needs (an `InputKind`, a case, a target).
- `--full --part NAME` runs only one part of it (`rust`, `fuzz`, `web`, `crates-1`, `crates-2`:
  `crates/xtask/src/parts.rs`), to repeat what failed in one CI job.
- The kani and miri steps are `skip` without Kani (`cargo install --locked kani-verifier &&
  cargo kani setup`) or nightly's miri component; `just kani` and `just miri`
  install them. A failed proof prints its failed checks in `out/check/kani.log`.
- The browser e2e step needs `web/engine/pkg` (`scripts/build-web.sh engine`) and Playwright;
  it is reported as `skip` without them. Build the package when the change touches `web/`.
- When the change is on a hot path (`crates/gay-core/src/game/`, `crates/gay-core/src/driver.ys`, `crates/gay-render/src/draw/`,
  `crates/gay-core/prelude/`, `web/engine.js`), also run
  `just perf --against OTHER/gay`, with a `gay` built from main, and report any slowdown.

## 3. Read the comments the change left behind

```bash
cargo xtask stale-comments          # since the branch left origin/main, uncommitted changes too
```

It lists each function or type whose code changed while the comment in front of it didn't. Read
every one against the code as it is now: correct it when it is wrong, delete it when it only says
the code again, and leave it when it still holds, as most do. A listed comment that describes
another function was cut off from its own by code put in between: move it back. When you review a
pull request, run it on that branch and do the same.

## 4. Look at the interfaces the change widened

Only for what this change touches: a function that got more arguments, a `too_many_arguments`
switched off, a type or module with more public functions. Ask what the caller could stop knowing:
an argument that follows from another, a flag that makes two functions of one, a value the callee
can fetch or keep itself. Merge or hide those. Don't pack the arguments into a struct only to get
under the limit. When each one is really needed, keep them and say why in the lint's `reason`.

## 5. See the change working

Tests passing isn't the same as the feature working. Pick what fits the change:

| Change | How to see it |
|---|---|
| Game logic, prelude | Add or extend a test in `<game>/tests/*.ys` (see `docs/testing.md`) and run `gay test <game>`. |
| Drawing, shaders, 3D, UI kit | `./target/release/gay shot examples/games/<g> --out out/<g>.png --ticks 30` (add `--input FILE` for recorded input) and look at the PNG. |
| Input, window, hot reload, audio | Run in a window under Xvfb and drive it with `xdotool`, capture with `import` (the commands are in CLAUDE.md). |
| Scene editor | `gay edit <game> --cmd '...'` with a `{cmd: shot, out: out/x.png}` at the end (see `docs/editor.md`), or Xvfb for mouse work. |
| Browser (`web/`) | Build what the browser needs with `scripts/build-web.sh`, serve with `python3 web/serve.py`, and drive the page with the preinstalled Playwright Chromium. Check WebGL2 (and WebGPU by readback) when drawing changed. |
| Multiplayer | `gay-server run examples/server/relay` plus two clients (two desktop `run --net`, or desktop and a browser page), and compare their states. |

Look at every screenshot you take before you describe it. Screenshots for the person go
in `/mnt/project-files/<topic>/`, at device scale 2; scratch ones in `out/`.

## 6. Report

Give a short table of what ran, with `ok`, `FAIL` or `skip`, the time it took, and the
reason for each skip. Then how many comments step 3 listed and which you changed, and a line on
what you saw in step 5, with the screenshots attached.
Add what `cargo xtask pr-size` prints, and act on its advice before you open the pull request.
Say whether you hit a quirk of YS or the engine, and which step of `/quirk` it reached.
Say a change is verified only when every step that applies passed. A skipped step that
applies to the change, such as no `web/engine/pkg` for a `web/` change, means it's not verified yet.
