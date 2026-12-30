---
name: quirk
description: What to do with a surprise in YS, the prelude or the engine, so that nobody meets it twice. Read it when code gives an answer you didn't expect, when you are about to write a workaround or a note that says "beware", or when you make the same mistake a second time. It helps to pick between fixing the engine, a lint rule, a clear error and a line in the docs.
---

# /quirk

A quirk is behaviour that surprises someone who reads the docs and writes sensible code: a call that
silently does nothing, a name that means something else, a value of the wrong type three functions
later. Working around it helps you once. Take it as far up this list as it goes, then finish your task.

First make it small: the shortest YS that shows it, run with `gay test` or `gay script`. If the small
one behaves, the cause is in your code. Look in `docs/yamlscript.md`, `docs/lint.md` and
`docs/known-limits.md` in case it is known.

## 1. Fix the engine

When it is a bug, or a design nobody would choose again: fix it, with a test. A breaking change needs
its changelog file (`changelog.d/README.md`). When the fix is too big for the task at hand, open an
issue with the small example, and go on down the list for the meantime.

## 2. A lint rule

When the engine is right, or can't change (YS itself reads it so), and the source alone shows the
mistake. A good rule finds it without running the game and is hardly ever wrong.

- The rules are listed in `crates/gay-ys-host/src/rules.rs`; `docs/lint.md` needs a row for each. The
  message says what to write instead.
- A mistake that only one plugin's users can make goes in that plugin's own rules (`docs/lint.md`,
  "Rules that come with a plugin").
- Before it goes in, run it over every game here, `gay lint examples/games/* apps/*`, and over those of
  gay-engine-examples. Read each find and count the real and the false ones; the pull request
  gives both numbers. With more than a stray false find, narrow the rule, put it in the `pedantic`
  group, or go to step 3.
- For Rust and JavaScript the same place is clippy (`clippy.toml`) or a task in `crates/xtask`.

## 3. A clear error when it runs

When only the running game knows: stop there, or say so in the log, with the name, the value it got
and what it wanted. An error beats a wrong value that travels on.

## 4. A line in the docs

When none of these fits. A trap of YS goes in `docs/yamlscript.md`, a limit in
`docs/known-limits.md`, anything else on the page of the function it is about. Give the wrong line and
the right one.

A comment in the game or a private note is no step: the next one to meet the quirk won't see it.

## Report

Say in the pull request, or in your reply, what the quirk was and which step it reached. Keep the fix
in a pull request of its own when it isn't what the task was about.
