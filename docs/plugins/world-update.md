# world-update: updating other people's worlds

A hub that hosts signed worlds ([games from game packages](../prelude/host.md#games-from-game-packages))
keeps them up to date with this plugin while the player is in them. It reads each world's
[release statement](../release-statements.md), decides by a policy whether to update and when to ask
the player, downloads only what changed, tries the new version beside the one that plays, hands the
old state over, shows the new one and keeps it. Anything that fails leaves the old version playing.
The code is in [`plugins/world-update/`](../../plugins/world-update/).

```yaml
FOREST =: 'https://shelf.example.org/carts/7.gay'

defn init(env):
  fx(hash-map("wu" wu-new()) hash-map("http" "get" "id" "forest" "url" FOREST "as" "pack" "name" "forest" "game" true))

defn update(s in):
  s =: if(http-ok?(in "forest") opened(s get(http-answer(in "forest") "hash")) s)
  =>: wu-update(s in)

defn opened(s hash):
  w =: hash-map("game" "bogay.dev/forest" "did" "did:web:bogay.dev" "hash" hash "version" "1.0.0"
                "allow" [] "sources" ["https://shelf.example.org/carts/7.release.json"])
  =>: wu-open(wu-track(s "forest" w) "forest")

defn view(s):
  vector: host-viewport(wu-shown(s "forest") [0 0 640 360] {"input" true})
```

The engine keeps the rules no hub can break: the same signer, versions that only go up, the sandbox
([Sandboxed runs](../sharing.md#sandboxed-runs)). This plugin is the policy, which a hub may
change.

## Using it

Name it in `requires:` in the hub's `config()`, and in each world that takes an older version's state
over while it plays:

```yaml
defn config()::
  title: Hub
  requires: [world-update]
  http: {hosts: [shelf.example.org]}
```

## Keeping a world up to date

1. `wu-track(s id w)` starts keeping world `id`: its `"game"` id, its signer `"did"`, the `"hash"`
   and `"version"` that play, what its sandbox was given (`"allow"`), and the `"sources"` of its
   release statement, tried in turn (a shelf entry's `release` first, the author's
   `https://<domain>/.well-known/gay/<name>.json` last).
2. `wu-open(s id)` gives the effects that open it, playing. Open it this way each time the player
   enters it, so that a version that waits for the next entry opens then. When the player leaves,
   close `wu-shown(s id)`: a swap that was under way then waits for the next entry too.
3. `wu-update(s in)` every update looks at the statement when it is time (every `"every"` seconds
   of play, and at once at first), follows downloads and swaps, and gives the state with its
   effects. Draw and talk to `wu-shown(s id)`: after a swap the world plays under another hosted
   id.
   A statement names a version's package by the owner's file name (`forest-1.1.0.gay`), which a
   gay-server [shelf](shelf.md) keeps under another (`carts/8.gay`). So for a source on such a
   shelf (`<shelf>/carts/<n>.release.json`), the plugin first reads `<shelf>/shelf.json` and
   downloads the entry with the version's `hash`.
4. `wu-events(s)` says what happened this update: `updated`, `switched` (the shown id changed),
   `opened`, `ready` (applies at the next entry), `failed` (with `why`), `yanked`, `unknown` (no
   source gave a statement that checks out), `rolled-back`.

Keep `wu-kept(s)` in the hub's saves and pass it to `wu-new(opts kept)`: the versions that play,
what each world was given, pins, and when each version was first seen. Track only the worlds it
doesn't have (`wu-world(s id)` is nil): tracking one again with the version it first had would open
that version, which the engine refuses once a newer one was kept.

## Asking the player

A new version applies by itself only when the policy allows; otherwise it waits in `wu-asks(s)`:
`[{"world" id "version" v "hash" h "more" [..] "why" "first"|"more"}]`. Show it, and pass the
player's answer to `wu-answer(s id choice)`:

- `"now"` downloads it and grants what it asks for.
- `"later"` lets it apply by itself once it waited. A version that wants more than the world has
  asks again only after the wait (`"wait"`), not at every look.
- `"pin"` keeps the version that plays. A pinned world still says when its version is yanked.

The policy, in order:

1. A pinned world stays (`wu-pin(s id)`, `wu-unpin(s id)`).
2. A version that wants more than the world was given always asks: an `http` host not in
   `allow`, `net` (or a relay) without `"net"`, or a shared-state key the world may not write.
   `"more"` lists them (`"http api.example.com"`, `"net"`, `"shared items"`).
3. A world whose signer is in `"own"` updates at once, unasked (your own worlds).
4. The first update of a world asks, once.
5. After that a version applies by itself once it was known here for `"wait"` seconds (48 hours),
   counted from the first statement that listed it on this machine. A yanked version that plays
   moves on without the wait.

A version that failed here (it didn't load, took too long or refused the old state) isn't tried
again by itself.

## Swapping while the player is in it

When the statement says the new version takes over the running one's state (its `migrates-from` is
the running version or older; `gay bundle --sign --migrates-from V`), the swap happens live:

1. The new version opens beside the old one as a trial (`host-open-pack` with `"trial" true`), so
   its version is not yet the floor.
2. Once it loaded, the old one pauses and gives its state (`host-state`).
3. The new one gets `{"update" {"from" old-version "state" st}}` and plays.
4. When it answers `{"updated" true}`, it shows (`switched`); a tick later it is confirmed
   (`host-confirm`) and the old one closes (`updated`).

When the player leaves in the middle, or the old version breaks, the new one waits for the next
entry (`ready`). A load error, a timeout (`"timeout"` seconds) or `{"updated" false}` closes the new version and
plays the old one on (`failed`). Without `migrates-from` the download waits (`ready`) and the next
`wu-open` tries the new version first, keeping it once it ran an update.

In the world, `wu-handover(s in migrate)` answers the handover. `migrate(st from)` gives this
version's state from an older one's (`from` is its version), or nil when it can't:

```yaml
defn migrate(st from): when((from == "1.0.0") assoc(st "pears" 0))

defn update(s in): wu-handover(s in migrate) || play(s in)
```

Physics bodies and music start afresh in the new version's process: restore what matters in
`migrate`.

## Shared state

A world asks its hub to change shared state with `to-host` ([Messages and shared
state](../prelude/host.md#messages-and-shared-state)). `wu-may-set?(s id k)` says whether world
`id` may write key `k`: a key every world may write (`"shared"` in the options) or one it was
granted. A world names the keys it wants in its `config()` (`package: {shared: [items]}`), and `gay bundle
--sign` signs them into its statement's `wants`, so a new version that wants a key it wasn't
granted asks first.

## Going back

`wu-roll-back(s id)` goes back to the version before the last update, once: the saves from before
the update come back (what was saved since is lost, so say so) and the world stays pinned there.

## A hub that does it

[`examples/games/waypost`](../../examples/games/waypost) keeps the Orchard, a world signed by
`orchard.example`, up to date: `examples/games/waypost/orchard.sh 1` publishes 1.0.0 and
`orchard.sh 2` publishes 2.0.0, which wants the shared key `apples`. The hub asks (Y, L, P), and
answered in the Orchard, 2.0.0 takes over where the player stands.

## Functions

| Function | What it does |
| --- | --- |
| `wu-new(opts={} kept={})` | The plugin's state: options over the defaults below, and the worlds `wu-kept` gave. Keep it under `s.wu`. |
| `wu-track(s id w)` | Starts keeping world `id` (or changes what is known of it); returns `s`. |
| `wu-open(s id)` | The state and the effects that open world `id`, playing (`fx`). |
| `wu-update(s in)` | Every update: polls, downloads, swaps; returns the state and its effects (`fx`). |
| `wu-world(s id)` | World `id`'s record (`"version"`, `"hash"`, `"allow"`, `"pinned"`, ...), or nil when it isn't tracked. |
| `wu-shown(s id)` | The hosted id that shows world `id` now. |
| `wu-events(s)` | What happened this update, a list of `{"world" "event" ...}`. |
| `wu-asks(s)` | What waits for the player. |
| `wu-answer(s id choice)` | The player's answer: `"now"`, `"later"` or `"pin"`. Returns the state (with the download's effect for `"now"`). |
| `wu-pin(s id)`, `wu-unpin(s id)` | Keeps world `id` at the version that plays, or lets it update again. |
| `wu-roll-back(s id)` | Goes back to the version before the last update, once, pinned (`fx`). |
| `wu-may-set?(s id k)` | May world `id` write shared-state key `k`. |
| `wu-kept(s)` | What to save: the worlds' records without what is in flight. |
| `wu-handover(s in migrate)` | In a world: answers a handover with `migrate`'s state, or nil when none came. |
| `wu-older?(a b)` | Is version `a` older than `b`, as the engine compares them. |

## Keys

| Key | Default | Meaning |
| --- | --- | --- |
| `every` | 600 | Seconds of play between two looks at a world's statement. |
| `wait` | 172800 | Seconds a version is known here before it applies by itself (48 hours). |
| `timeout` | 30 | Seconds a new version may take to load and take the state over. |
| `shared` | `[]` | Shared-state keys every world may write. |
| `own` | `[]` | Signers (DIDs) whose worlds update at once, unasked. |

## In the browser

Release statements are checked on the desktop only for now (the browser answers `"as" "release"`
with an error), so the plugin finds no updates there and says `unknown`.

## Limits

- Worlds in a viewport only. A game in a window (`launch`) and the browser don't try versions yet.
- The wait counts time as the release statement's check gives it (`now`); a machine whose clock is
  wrong waits too long or too little.
- Third-party labels (a security notice from someone else) aren't read; the author's own `yanked`
  is.

## Tests

- `plugins/world-update/tests/world-update.ys` (`scripts/test-packages.sh world-update`): the
  policy, a whole live swap step by step, the failures, the next entry, going back, the world's
  side.
- `scripts/world-trial-test.sh` run 4 (in `cargo xtask check --full`): a hub keeps a signed world
  up to date on a real engine; a broken newest version fails as it is tried, then the one before it
  takes the state over and becomes the floor.
