# cloud-save: save slots kept on a server

Save slots kept on a server as well as on the player's machine, so progress
follows them to another computer or to the browser. The plugin is the client,
written on the [save](../prelude/save.md) and [http](../prelude/http.md) effects;
the server is [`examples/server/cloud-saves`](../../examples/server/cloud-saves/), a small
[gay-server](../server.md) app you run yourself. There is no new engine effect:
replays, `shot` and tests see the server's answers as input, like any `http` answer.
The code is in [`plugins/cloud-save/`](../../plugins/cloud-save/).

```yaml
SERVER =: 'https://saves.example.com'

defn config()::
  title: Mash
  engine: "0.2"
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

## Accounts

The server's accounts are **tokens**: no e-mail or password.

- `cloud-save-sign-up(s)` makes an account. The token comes back in the answer and the plugin
  keeps it as the http secret `"cloud-save"` ([secrets](../prelude/http.md#secrets-api-tokens)), so
  it is never in the state, saves or the F1 pane; every request names it in a header. This
  machine's slots are then sent up.
- For a **second device**, `cloud-save-link-code(s)` on the first asks for a code like
  `7F3A2-9C01B` (a `"code"` event, and `cloud-save-code(s)`), which works once, for ten minutes.
  `cloud-save-link(s code)` on the second signs it in to the same account with a token of its own,
  and the account's slots come over (slots both have, with different data, are conflicts, as above).
- `cloud-save-sign-out(s)` makes the server forget this machine's token;
  `cloud-save-delete-account(s)` deletes the account, its slots and every device's tokens. The slots
  on this machine stay either way.
- With no token kept (the first run, or a run that doesn't keep secrets: `replay`, `shot`,
  `test`, online games), the pull answers at once and the status is `"signed-out"`.

The answers to sign-up and link carry the token, and `run --record` writes every http answer into
the recording, so a recording made while signing in holds that device's token: sign out (which
ends it on the server) before sharing such a recording.

## Calls

| Call | What it does |
|---|---|
| `cloud-save-start(s env opts)` | s with the plugin's state (in `s["cloud-save"]`); pulls on the first step. opts below |
| `cloud-save-step(s in [dt])` | answers, settle timers and requests: `[s effects events]`. Once per update, after the code that saves |
| `cloud-save-game(s data [slot])` | save the slot (`"main"`) here now and there once it settles |
| `cloud-save-sign-up(s)`, `cloud-save-link(s code)` | sign in: a new account, or the account of a code |
| `cloud-save-link-code(s)` | ask for a code for another device |
| `cloud-save-sign-out(s)`, `cloud-save-delete-account(s)` | forget this token, or the whole account |
| `cloud-save-resolve(s slot keep)` | settle a conflict: `"local"` or `"cloud"` |
| `cloud-save-status(s)` | `"starting"` (until the first pull answers), `"signed-out"`, `"conflict"`, `"offline"`, `"syncing"` or `"synced"` |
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
| `"secret"` | the secret the token is kept under (`"cloud-save"`) |
| `"sign-up-key"` | sent when making an account, for a server with `SIGNUP_KEY` |

Events (`r.2`), each a map with a `"name"`:

| Name | With | When |
|---|---|---|
| `"pulled"` | `"slot"`, `"data"` | the server's slot was newer and is now saved here: put it in the state (`nil`: it was deleted) |
| `"conflict"` | `"slot"`, `"local"`, `"cloud"`, `"at"` | both sides changed the slot (`"on-conflict" "ask"`) |
| `"signed-in"` | `"account"` | after sign-up or link |
| `"signed-out"` | | no token, a token the server no longer knows, or after sign-out |
| `"deleted"` | | after `cloud-save-delete-account` |
| `"code"` | `"code"`, `"expires"` | after `cloud-save-link-code` |
| `"error"` | `"error"`, `"slot"` | a refusal trying again won't fix: a slot too big, no room, a wrong code |

## The server

`examples/server/cloud-saves` is a gay-server app with four tables in SQLite (tokens, saves, codes, and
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

A game's synced slots come back in one answer, which the engine takes up to 1 MB.

Not there yet: logging in with the relay's login tokens (`verify-jwt`), and the Cloudflare Workers
build hasn't been tried with this app.
