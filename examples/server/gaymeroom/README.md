# GAYmeroom: one server for several games

GAYmeroom ("game room") is a server put together from [server plugins](../../../docs/server.md#built-in-plugins):
each is wired by a few lines in `main.ys`, and `config/games.yaml` says which games it serves. It has six parts:

- **Players' accounts**, from the [auth plugin](../../../docs/plugins/auth.md#players-of-a-game): a game makes one
  without asking for a name or a password, and a code signs the player in on another device.
- **Cloud saves**, from the [cloud-save plugin](../../../docs/plugins/cloud-save.md): a player's save slots follow them
  to another device. Keepsake is a game with them: `gay run examples/games/keepsake`.
- **Works shared by a link**, from the [creation-links plugin](../../../docs/plugins/creation-links.md): a game
  uploads what a player made and gets a link, whoever has the link opens it, and the player who uploaded it can
  delete it.
- **Whole games and worlds** from the authors the operator adds, from the
  [shelf plugin](../../../docs/plugins/shelf.md): a launcher such as Gatehouse lists them with this server's address
  and `/games`, so `http://127.0.0.1:7882/games`.
- **Problem reports and clips**, from the [share plugin](../../../docs/plugins/share.md#a-relay): what a player
  sends with F8 or F9 is kept for the operator's page, and goes to a Discord channel too when you set one.
- **The operator's page** at `/admin`, from the [admin plugin](../../../docs/plugins/admin.md).

```bash
cargo build --release -p gay-server
ADMIN_KEY=$(openssl rand -hex 32) target/release/gay-server run examples/server/gaymeroom   # http://127.0.0.1:7882
gay run rulewright --server creation-links=http://127.0.0.1:7882
gay run examples/games/ledge --server reports=http://127.0.0.1:7882   # F8 reports a problem, F9 sends a clip
target/release/gay-server routes examples/server/gaymeroom      # every address, and what it goes through
target/release/gay-server test examples/server/gaymeroom --db   # what it refuses
target/release/gay script tests/server/creation-links.e2e.ys    # whole uploads, on both targets
target/release/gay script tests/server/shelf-authors.e2e.ys     # authors and their games
target/release/gay script tests/server/players.e2e.ys           # accounts and codes
target/release/gay script tests/server/cloud-save.e2e.ys        # save slots
target/release/gay script tests/server/reports.e2e.ys           # problem reports
```

## Adding a game

To run one for your own games, copy this folder and put them in `config/games.yaml`. The server refuses a game
that isn't there, and a part that the game's entry doesn't name.

| Key | Meaning |
|---|---|
| `name` | what players see |
| `play` | where the game runs in a browser, for the button on a work's page |
| `saves` | cloud saves: `slots`, how many an account has (8), and `slot-kb`, the size of one (60). `{}` for those |
| `creations` | works shared by a link: `id`, the game's package id, and `kinds`, the kinds it takes |
| `reports` | problem reports and clips: `{}`, or `versions`, a list of the versions still looked at. `name` is the one the game gives the share plugin |

## Settings

| Name | Meaning |
|---|---|
| `ADMIN_EMAIL` | the operator's address, for sign-in links to `/admin` |
| `EMAIL_PROVIDER`, `EMAIL_FROM` | how that mail is sent and from which address: `worker` on Cloudflare, `log` while you try it ([email](../../../docs/plugins/email.md)) |
| `ADMIN_KEY` | a secret, optional: a key for `/admin`, long and random, for scripts and where no mail can be sent |
| `DISCORD_PRIVATE` | a secret, optional: the webhook of a Discord channel that gets every report too |
| `PUBLIC_URL` | the `https://` address the server is at. Sign-in links and passkeys need it, and with it the cookie of `/admin` goes over https alone; the Website workflow sets it |
| `SHELF_TITLE` | what a launcher shows above the games |
| `UPLOADS` | `off`: no new works and no new accounts for now. What is there goes on |

## What the operator does

Open `/admin` and sign in: by a link mailed to `ADMIN_EMAIL`, with `ADMIN_KEY`, or with a passkey added after
that ([Ways to sign in](../../../docs/plugins/admin.md#ways-to-sign-in)). **Reported works** has what visitors reported, newest first, and
**Works** has all of them, with a search. Hiding a work stops every link with the same content, and it can't come
back under another title ([Taking a work down](../../../docs/plugins/creation-links.md#taking-a-work-down)). The
**Log** says what was done. **Games** and **Authors** are for whole games: add an author by a name, and send them the token that the page
shows once ([Authors](../../../docs/plugins/shelf.md#authors)). An author has 200 MB, and all of them together 1 GB
(`shelf-options` in `main.ys`).

**Players** has every account. A player who lost their devices gets a new code there, and nobody checks who asks:
ask first for the account's name, which the game shows them. An account can be stopped, or deleted with everything in it.
**Saves** shows
what is in a save, for a player who asks about one, and each look goes in the log. Every night the accounts with no device left and nothing in them go.

**Problem reports** has what players sent, with the picture, the film and the private files. They go after 90
days, and all of them together take at most 2 GB (`report-options` in `main.ys`).

The same works from a script:

```bash
curl -H "authorization: Bearer $ADMIN_KEY" $SERVER/admin/creation-reports
curl -H "authorization: Bearer $ADMIN_KEY" -d id=K7QX2M9ARTB4 $SERVER/admin/creations/do/hide
```

## On Cloudflare Workers

```bash
target/release/gay-server build examples/server/gaymeroom --target workers --out gaymeroom \
  --var ADMIN_EMAIL=you@example.com --var EMAIL_PROVIDER=worker --var EMAIL_FROM=gaymeroom@<your subdomain>.workers.dev \
  --var PUBLIC_URL=https://gaymeroom.<your subdomain>.workers.dev
cd gaymeroom
npx wrangler d1 create gaymeroom                 # put the id it prints in wrangler.toml
npx wrangler r2 bucket create gaymeroom-blobs
npx wrangler deploy
```

The Website workflow deploys it with the other server apps once `website/workers.toml` has this table, and gives
its address to the games on the site under each name in `servers`:

```toml
[gaymeroom]
worker = "gaymeroom"
servers = ["creation-links", "saves", "reports"]
d1 = "the database id"
r2 = "gaymeroom-blobs"
```

The address is one that you confirmed at Cloudflare (Email Routing > Destination Addresses). The workflow takes it
from the repository secret `ADMIN_EMAIL`, and `ADMIN_KEY` from `GAYMEROOM_ADMIN_KEY`; either can be left out.
