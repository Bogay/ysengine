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
under the item. Links start from the repo root, where `CHANGELOG.md` is
(`[docs/3d.md](docs/3d.md)`), so they don't open from the file itself.

```markdown
**Simpler meshes far away.** `mesh` and `meshes` take `lod: [[distance mesh] ...]` and draw
simpler meshes farther from the camera ([docs/3d.md](docs/3d.md)).
```

A `breaking` entry says **Breaking** in its text, with what to change. A change no game author
notices, such as a refactor or a test, needs no file.

## Checks

The `changelog` step of `cargo xtask check` reads every file here and fails on a bad name, an
empty file, a leading `- `, a heading, or a breaking entry that doesn't say **Breaking**.
