# Players' works shared by a link

The server for the [creation-links plugin](../../../docs/plugins/creation-links.md): a game uploads what a
player made and gets a link, whoever has the link opens it, and the player who uploaded it can delete
it. The rules are in the plugin; this app names the games.

```bash
cargo build --release -p gay-server
ADMIN_KEY=$(openssl rand -hex 32) target/release/gay-server run examples/server/creation-links   # http://127.0.0.1:7882
gay run rulewright --server creation-links=http://127.0.0.1:7882
target/release/gay-server test examples/server/creation-links --db   # what it refuses
target/release/gay script tests/server/creation-links.e2e.ys         # whole uploads, on both targets
```

## Settings

`GAMES` in `main.ys` lists the games it takes works of, with their kinds. To run one for your own game, copy
this folder and put your game there.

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
target/release/gay-server build examples/server/creation-links --target workers --out creation-links
cd creation-links
npx wrangler d1 create gay-creation-links                 # put the id it prints in wrangler.toml
npx wrangler r2 bucket create gay-creation-links-blobs
npx wrangler deploy
npx wrangler secret put ADMIN_KEY
```

The Website workflow deploys it with the other server apps once `website/workers.toml` has its database and
bucket, and gives its address to the games on the site:

```toml
[creation-links]
d1 = "the database id"
r2 = "gay-creation-links-blobs"
```

With a repository secret `CREATIONS_ADMIN_KEY` the workflow sets `ADMIN_KEY` too.
