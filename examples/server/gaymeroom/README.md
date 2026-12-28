# GAYmeroom: one server for several games

GAYmeroom ("game room") is a server put together from [server plugins](../../../docs/server.md#built-in-plugins):
each is wired by a few lines in `main.ys`, and `config/games.yaml` says which games it serves. So far it has one
part, the works that players share by a link, from the
[creation-links plugin](../../../docs/plugins/creation-links.md): a game uploads what a player made and gets a
link, whoever has the link opens it, and the player who uploaded it can delete it.

```bash
cargo build --release -p gay-server
ADMIN_KEY=$(openssl rand -hex 32) target/release/gay-server run examples/server/gaymeroom   # http://127.0.0.1:7882
gay run rulewright --server creation-links=http://127.0.0.1:7882
target/release/gay-server routes examples/server/gaymeroom      # every address, and what it goes through
target/release/gay-server test examples/server/gaymeroom --db   # what it refuses
target/release/gay script tests/server/creation-links.e2e.ys    # whole uploads, on both targets
```

## Adding a game

To run one for your own games, copy this folder and put them in `config/games.yaml`. The server refuses a game
that isn't there, and a part that the game's entry doesn't name.

| Key | Meaning |
|---|---|
| `name` | what players see |
| `play` | where the game runs in a browser, for the button on a work's page |
| `creations` | works shared by a link: `id`, the game's package id, and `kinds`, the kinds it takes |

## Settings

| Name | Meaning |
|---|---|
| `ADMIN_KEY` | a secret: the operator's key, long and random. Without it nobody can hide a work |
| `UPLOADS` | `off`: no new works for now. The links there are go on |

## What the operator does

```bash
# What was reported, newest first
curl -H "authorization: Bearer $ADMIN_KEY" $SERVER/admin/creations/reports
# Take a work down, by the code in its link. The same content can't come back under another title
curl -X POST -H "authorization: Bearer $ADMIN_KEY" $SERVER/admin/creations/K7QX2M9ARTB4/hide
```

`show`, `keep` and `delete` in place of `hide` take that back, put the reports aside, and delete one link
([Taking a work down](../../../docs/plugins/creation-links.md#taking-a-work-down)).

## On Cloudflare Workers

```bash
target/release/gay-server build examples/server/gaymeroom --target workers --out gaymeroom
cd gaymeroom
npx wrangler d1 create gaymeroom                 # put the id it prints in wrangler.toml
npx wrangler r2 bucket create gaymeroom-blobs
npx wrangler deploy
npx wrangler secret put ADMIN_KEY
```

The Website workflow deploys it with the other server apps once `website/workers.toml` has this table, and gives
its address to the games on the site under each name in `servers`:

```toml
[gaymeroom]
worker = "gaymeroom"
servers = ["creation-links"]
d1 = "the database id"
r2 = "gaymeroom-blobs"
```

With a repository secret `GAYMEROOM_ADMIN_KEY` the workflow sets `ADMIN_KEY` too.
