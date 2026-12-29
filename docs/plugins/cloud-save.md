# cloud-save: save slots kept on a server

Save slots kept on a server as well as on the player's machine, so progress
follows them to another computer or to the browser. The plugin has two halves: the
game's, written on the [save](../prelude/save.md) and [http](../prelude/http.md) effects, and
the server's, for a [gay-server](../server.md) app you run yourself such as
[`examples/server/gaymeroom`](../../examples/server/gaymeroom/). There is no new engine effect:
replays, `shot` and tests see the server's answers as input, like any `http` answer.
The code is in [`plugins/cloud-save/`](../../plugins/cloud-save/).

```yaml
SERVER =: 'https://saves.example.com'

defn config()::
  title: Mash
  engine: "0.8"
  http: {hosts: [saves.example.com]}
  requires: [cloud-save]

defn init(env):
  s =: hash-map("best" load-save(env {"best" 0}).best)
  =>: cloud-save-start(s env {"url" SERVER "game" "mash"})

defn update(s in):
  s =: play(s in)
  s =: if(beat-best?(s) cloud-save-game(assoc(s "best" s.score) {"best" s.score}) s)
  r =: cloud-save-step(s in)                  # [s effects events], last thing in update
  =>: apply(fx reduce(on-cloud r.0 r.2) r.1)

defn on-cloud(s e):
  if e.name == "pulled":
    assoc(s "best" get(e.data "best" 0))     # newer from another device
    s
```

`examples/games/keepsake` is a whole game built this way: a garden, a Sign up button, link codes and a
"keep which?" choice when two machines changed it apart.

## How it syncs

- `cloud-save-game(s data slot)` saves the slot **here at once** (the `save` effect) and sends it
  to the server once it has stayed the same for `"settle"` seconds (3), so a game that saves every
  few seconds sends one request, not one per save. `nil` deletes the slot, here and there.
- At start it **pulls** the synced slots. For each slot, what was last synced (kept in the save slot
  `_cloud-save`) decides which way it goes:

  | Server | This machine | Then |
  |---|---|---|
  | has no slot | has one | sent up |
  | the version last synced | unchanged | nothing |
  | the version last synced | changed since | sent up |
  | newer | unchanged | saved here, and a `"pulled"` event |
  | newer | changed since | a conflict |
  | has one, never synced here | has none | saved here, `"pulled"` |

- Every slot on the server has a **version**, one more on each write. A write names the version it
  replaces; if another device wrote first, the server refuses it (409) and sends its slot, which is a
  conflict too. So two machines never overwrite each other without a word. When both sides hold
  the same data it isn't a conflict: the slot counts as synced at the server's version.
- **Conflicts** follow `"on-conflict"`: `"ask"` (the default) sends a `"conflict"` event with both
  sides and waits for `cloud-save-resolve(s slot "local")` or `(s slot "cloud")`; `"local"` sends
  this machine's slot over the server's (last write wins); `"cloud"` takes the server's.
- **Offline** (no answer, a 5xx): the slot stays on this machine and the request is tried again
  2, 4, 8 ... up to 60 seconds later. The game keeps running and saving here meanwhile.

Turn-based games (`tick-rate: 0`) are woken for answers, but settle timers count `input.dt`:
pass `cloud-save-step(s in 1)` to count turns instead.

## A save from a newer version of the game

A player updates the game on one computer and not on the other. The new version writes saves the old one
can't read, and the old one would send its own over them. `"save-version"` prevents that:

```yaml
cloud-save-start(s env {"url" SERVER "game" "mash" "save-version" 2})
```

It is the form of the saves this version of the game writes, and the newest it reads: a whole number, 1 unless
given, that you raise when an older version couldn't read them any more. The plugin sends it with each
save. When the server's slot has a higher one:

- it stays there as it is: it isn't taken here, no conflict asks about it, and this machine's slot isn't sent.
  The server refuses such a write too, whatever its version;
- the game gets an `"update-needed"` event with the `"slot"` and its `"save-version"`, and the status is
  `"update-needed"`. The game asks the player to update; it still saves on this machine.

After the update, the slot comes over as any other. A lower number than the game's is no obstacle:
turning an old save into a new one stays the game's work, in its `upgrade`
([Stability](../stability.md)). The server never looks into a save.

## Accounts

An account needs no e-mail, name or password. The engine makes a random key for the server
([a key the game never sees](../prelude/http.md#a-key-the-game-never-sees)), and that key signs in.

- `cloud-save-sign-up(s)` makes an account for this machine's key. The key is the http secret
  `server-key-name(url)`, so it is never in the state, saves or the F1 pane, and what the player shares with
  [creation-links](creation-links.md) on the same server is in the same account. This machine's slots
  are then sent up.
- For a **second device**, `cloud-save-link-code(s)` on the first asks for a code like
  `7F3A2-9C01B` (a `"code"` event, and `cloud-save-code(s)`), which works once, for ten minutes.
  `cloud-save-link(s code)` on the second signs it in to the same account with a key of its own,
  and the account's slots come over (slots both have, with different data, are conflicts, as above).
- `cloud-save-sign-out(s)` makes the server forget this machine's key. On the account's last device a
  `"last-device"` event comes instead, as nobody gets at the account after it: the game asks the player, and
  `cloud-save-sign-out(s true)` does it.
- `cloud-save-delete-account(s)` deletes the account, everything in it and every device's keys. The slots
  on this machine stay either way.
- With no key kept (the first run, or a run that doesn't keep secrets: `replay`, `shot`,
  `test`, online games), the pull answers at once and the status is `"signed-out"`.

`examples/server/cloud-saves`, the older server, makes the key itself and answers sign-up with it (a **token**),
which the plugin keeps as the secret instead. `run --record` writes every http answer into the recording, so there a
recording made while signing in holds that device's token: sign out before sharing one.

A game whose accounts come from elsewhere, such as an API token of the [auth](auth.md) plugin, names the secret that
holds it in `"secret"` and doesn't call sign-up.

## Calls

| Call | What it does |
|---|---|
| `cloud-save-start(s env opts)` | s with the plugin's state (in `s["cloud-save"]`); pulls on the first step. opts below |
| `cloud-save-step(s in [dt])` | answers, settle timers and requests: `[s effects events]`. Once per update, after the code that saves |
| `cloud-save-game(s data [slot])` | save the slot (`"main"`) here now and there once it settles |
| `cloud-save-sign-up(s)`, `cloud-save-link(s code)` | sign in: a new account, or the account of a code |
| `cloud-save-link-code(s)` | ask for a code for another device |
| `cloud-save-sign-out(s [last])`, `cloud-save-delete-account(s)` | forget this key (`last` true: also the account's last), or the whole account |
| `cloud-save-resolve(s slot keep)` | settle a conflict: `"local"` or `"cloud"` |
| `cloud-save-status(s)` | `"starting"` (until the first pull answers), `"signed-out"`, `"update-needed"`, `"conflict"`, `"offline"`, `"syncing"` or `"synced"` |
| `cloud-save-code(s)` | the last code: `{"code" "expires"}`, or nil |
| `cloud-save-account(s)` | the account's id, once signed in this run |
| `cloud-save-conflicts(s)` | `{slot {"version" "at" "data"}}`: the server's side of each waiting conflict |

Options of `cloud-save-start`:

| Option | |
|---|---|
| `"url"` | the server (`http://` or `https://`); its host must be in config's `http: hosts` |
| `"game"` | the game's name on the server: 1 to 64 letters, digits, `_`, `.`, `-` |
| `"slots"` | the slots it syncs, `["main"]` by default; others `cloud-save-game` only saves here. Not `_` slots |
| `"settle"` | seconds a slot stays unchanged before it is sent (3) |
| `"on-conflict"` | `"ask"` (default), `"local"` or `"cloud"` |
| `"save-version"` | the form of the saves this version of the game writes and the newest it reads (1): [a save from a newer version](#a-save-from-a-newer-version-of-the-game) |
| `"secret"` | the secret that signs in (`server-key-name(url)`) |
| `"sign-up-key"` | sent when making an account, for `examples/server/cloud-saves` with `SIGNUP_KEY` |

Events (`r.2`), each a map with a `"name"`:

| Name | With | When |
|---|---|---|
| `"pulled"` | `"slot"`, `"data"` | the server's slot was newer and is now saved here: put it in the state (`nil`: it was deleted) |
| `"conflict"` | `"slot"`, `"local"`, `"cloud"`, `"at"` | both sides changed the slot (`"on-conflict" "ask"`) |
| `"update-needed"` | `"slot"`, `"save-version"`, `"at"` | the server's slot is from a newer version of the game |
| `"signed-in"` | `"account"` | after sign-up or link |
| `"signed-out"` | | no key, a key the server has no account for, or after sign-out |
| `"last-device"` | | this is the account's last device: `cloud-save-sign-out(s true)` signs out all the same |
| `"deleted"` | | after `cloud-save-delete-account` |
| `"code"` | `"code"`, `"expires"` | after `cloud-save-link-code` |
| `"error"` | `"error"`, `"code"`, `"slot"` | a refusal trying again won't fix: a slot too big, no room, a wrong code. `"code"` is the server's word for it, for the game to put in its own language |

## A server for your game

An app has `requires: [rate-limit, auth, cloud-save]` in its `app.yaml`, a database, and two middlewares: the
[players' accounts](auth.md#players-of-a-game) and the saves.

```yaml
routes =: vec(concat(AUTH-PLAYER-ROUTES CLOUD-SAVE-ROUTES))
middleware =:: [cors, accounts, saves]

defn account-options(req): hash-map('forget' cloud-save-forget)
defn accounts(next): auth-players-with(next account-options)

GAMES =::
  mash: {slots: 4, slot-kb: 60}
defn save-options(req): hash-map('games' GAMES)
defn saves(next): cloud-save-with(next save-options)

defn scheduled(event): auth-players-clean([CLOUD-SAVE-HOLDERS])
```

An app whose accounts are ordinary ones of the `auth` plugin puts `auth-load` in the place of `accounts`, and
the game sends an API token.

What `save-options` may give:

| Option | Default | Meaning |
|---|---|---|
| `'games'` | `{}` | `{name {'slots' n 'slot-kb' n}}`: the games it keeps saves of, by the game's `"game"`. An account has 8 slots of a game unless it says, each of at most 60 KB, which is what the engine sends. |
| `'total-mb'` | 500 | The size of all saves together. |
| `'writes'` | `[60 60]` | Writes of an account in that many seconds. |
| `'off'` | false | True keeps no new saves. The ones there are can be read. |

| Name | What it does |
|---|---|
| `cloud-save-forget(account)` | Deletes an account's saves, for the accounts' `'forget'`. |
| `cloud-save-clean(before)` | Deletes the saves that nobody wrote since a time in ms, for a server that keeps them only so long. |
| `CLOUD-SAVE-HOLDERS` | The query for the accounts that have saves, which stay when they have no device left. |
| `CLOUD-SAVE-SCREENS` | The operator's screen for the [admin](admin.md) plugin: every save, with a search by player or game, and its data. Each look at one goes in the log. |

| Request | Answer |
|---|---|
| `GET /games/<game>/saves?slot=a&slot=b` | `{slot {"version" "save-version" "at"}}`, with `"data"` for the slots named |
| `GET /games/<game>/saves/<slot>` | `{"version" "save-version" "at" "data"}`, or 404 |
| `POST /games/<game>/saves/<slot>` `{"data" d "base" v "save-version" n}` | `{"version" "save-version" "at"}`. 409 with the slot and `"code"`: `"changed"` when `base` isn't its version (0: only when there is none), `"update-needed"` when its save version is higher. No `base` overwrites whatever is there |

A refusal has `"code"` and `"error"`: `"signed-out"` (401), `"disabled"` (403, the operator stopped the account),
`"game"` or `"slot"` (404), `"too-big"` (413), `"limit"` (429), `"full"` (507: the account's slots, or the whole
server) and `"off"` (503).

A game's synced slots come back in one answer, which the engine takes up to 1 MB: keep `slots` times
`slot-kb` below that.

## The older server

`examples/server/cloud-saves` keeps accounts and saves in tables of its own, without the plugins above, and stays until
its copy online is replaced. It knows no `"save-version"`. It is a gay-server app with four tables in SQLite (tokens, saves, codes, and
sign-up tries per address). Run it as any gay-server app ([docs/server.md](../server.md)): `dev`
on your machine, `run` or the one-file `build` on a server, behind a proxy for HTTPS, or Docker.

```bash
cargo build --release -p gay-server
target/release/gay-server dev examples/server/cloud-saves      # http://127.0.0.1:8788
target/release/gay script tests/server/cloud-saves.e2e.ys   # its checks over HTTP
```

| Request | Answer |
|---|---|
| `POST /accounts` `{}` or `{"code" c}` | 201 `{"account" "token"}`: a new account, or the code's |
| `GET /account` | `{"account"}` |
| `POST /account/link-code` | 201 `{"code" "expires"}` |
| `POST /account/sign-out`, `POST /account/delete` | this token gone; or the account, its tokens and slots |
| `GET /games/<game>/saves?slot=a&slot=b` | `{slot {"version" "at"}}`, with `"data"` for the slots named |
| `GET /games/<game>/saves/<slot>` | `{"version" "at" "data"}`, or 404 |
| `POST /games/<game>/saves/<slot>` `{"data" d "base" v}` | `{"version" "at"}`; 409 with the slot when `base` isn't its version (0: only when there is none); no `base`: last write wins |

All but `/accounts` take `Authorization: Bearer <token>`. The server keeps only the SHA-256 of
tokens and codes. Settings, as environment variables (app.yaml `env`):

| Variable | |
|---|---|
| `ALLOW_ORIGIN` | the CORS origin for browser games, `*` when unset |
| `SIGNUP_KEY` | when set, new accounts need it as the bearer (a closed playtest); codes don't |
| `PER_MINUTE` | new accounts and code tries per address and minute (10) |
| `SLOTS` | slots per account, over all its games (64) |
| `SLOT_KB` | the largest slot, as JSON (60; the engine sends at most 64 KB) |
| `KEEP_DAYS` | when set, a nightly run (app.yaml `cron`, 04:00 UTC) deletes slots no one wrote for that many days and expired link codes; for a public demo server (the website's copy has 1). Unset keeps everything |

## In the browser

Everything works the same. The key is in the page's storage, sealed as every
[secret](../prelude/http.md#where-secrets-are-kept) is, and goes when the player clears the site's data: a second
device, or a code kept in time, is the way back in.

## Limits

- A player who loses every device asks the operator, who makes a code on the page of the account.
- The guard for newer saves knows only the number the game gives. A game that changes its saves without raising
  `"save-version"` is on its own.
- An older version of the game that doesn't use the plugin's guard yet is refused too, as it counts as 1.
- Logging in with the relay's login tokens (`verify-jwt`) isn't there.

## Tests

`plugins/cloud-save/tests/cloud-save.ys` plays the answers of a server to the game's half.
`tests/server/cloud-save.e2e.ys` runs the server's half in gaymeroom, on gay-server and as a Worker.
