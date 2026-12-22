**Trying a new version of a world.** `host-open-pack` takes `"trial" true`: the new version
of a signed world opens beside the old one with its own copy of the saves and doesn't raise
the version floor, so a broken update no longer locks the player out of the version before it.
`host-confirm(id)` keeps it (the slots it changed over the old version's) and `"rollback" true`
goes back one version once ([docs/prelude/host.md](docs/prelude/host.md#trying-a-new-version)).
