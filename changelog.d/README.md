# changelog.d: changes waiting for the next release

Each change a game author could notice gets a file of its own here, in the pull request that
makes it. Pull requests then never edit the same lines of `CHANGELOG.md`, so they don't conflict
there. `cargo xtask release` turns the files into the new version's section of `CHANGELOG.md`
and deletes them, the way [Vector](https://github.com/vectordotdev/vector/tree/master/changelog.d)
does it after towncrier.

## Writing one

Name the file `<name>.<kind>.md`:

- `name` is a few words about the change in a-z, 0-9 and `-` (`mesh-lod`, `1043-safari-export`).
- `kind` is `breaking`, `feature` or `fix`. The release lists breaking changes first, then
  features, then fixes, each kind in name order.

The file holds one entry, written as an item of `CHANGELOG.md` without its leading `- `: a bold
summary, then what changed for a game author. Its later lines may wrap; the release indents them
under the item.

```markdown
**Meshes have levels of detail.** A `mesh` draw takes `lod: [[dist model] ..]` and draws the
first model whose distance the camera is past.
```

A `breaking` entry says **Breaking** in its text, with what to change. One with no file here, a
refactor or a test, needs none.

## Checks

The `changelog` step of `cargo xtask check` reads every file here and fails on a bad name, an
empty file, a leading `- `, a heading, or a breaking entry that doesn't say **Breaking**.
