**Release statements.** `gay bundle --sign` writes `<name>.release.json` beside the package: the
game's versions, where to get each, what each wants from its sandbox, which take over a running
version's state (`--migrates-from V`) and which are taken back (`--yank V`), signed by the owner.
`http` with `"as" "release"` reads one and checks it against the key kept for the game, refusing
an expired one or one older than a statement seen before (desktop only for now). The shelf
package keeps and serves them (`PUT /api/releases`, the entry's `release`)
([docs/release-statements.md](docs/release-statements.md)).
