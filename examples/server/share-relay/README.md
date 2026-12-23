# A relay for clips and bug reports

The server for the [share plugin](../../../docs/plugins/share.md#a-relay): it takes clips and bug
reports from games, checks them, keeps their files and tells Discord, GitHub or both. The games hold
no webhook, so a public build can use it. The rules are in the plugin (`plugins/share/server/`); this
app names the games and the channels.

```bash
cargo build --release -p gay-server
export DISCORD_PRIVATE=https://discord.com/api/webhooks/...
target/release/gay-server run examples/server/share-relay        # http://localhost:7881/share
target/release/gay-server test examples/server/share-relay --db  # what it refuses
node tests/server/share-relay.e2e.mjs                            # whole reports, with stand-ins
```

## Settings

`GAMES` in `main.ys` lists the games it takes reports from. The rest are environment variables.
The webhooks, `GITHUB_TOKEN` and `R2_SECRET` are the app's `secrets:` (app.yaml): it holds a handle
for each, and the server sends a webhook's address to Discord alone and the token to GitHub alone.

| Name | Meaning |
|---|---|
| `DISCORD_PRIVATE` | the webhook of a channel only your team sees; needed unless GitHub is set |
| `DISCORD_CLIPS`, `DISCORD_REPORTS` | webhooks of channels others see. Without them everything goes to the private channel, for you to look at first |
| `DISCORD_FORUM` | `1`: `DISCORD_REPORTS` is a forum channel, so each report is a post |
| `DISCORD_GUILD` | the Discord server's id, for links between the messages |
| `DISCORD_ATTACH_MB` | how much of the files goes into a message (10); the rest gets links |
| `GITHUB_REPO`, `GITHUB_TOKEN` | `owner/name`, and a fine-grained token that may write its issues: each report opens one |
| `GITHUB_LABELS` | the issues' labels, `bug,player` |
| `GITHUB_PRIVATE` | `1`: only your team sees the repository, so issues link to the log and the recording too |
| `SHARE_URL` | this app's public address, which the links to the files start with; needed when it isn't `http://localhost:7881` |
| `KEEP_DAYS` | days until a report's files are deleted; without it they stay |
| `SHARE_OFF` | anything: every new report gets a 503 |
| `R2_ACCOUNT`, `R2_BUCKET`, `R2_KEY_ID`, `R2_SECRET` | players send files straight to the R2 bucket, up to 200 MB each (on Workers only) |
| `DISCORD_HOST`, `GITHUB_API` | a stand-in's host for Discord and address for GitHub's API, for tests |

## On Cloudflare Workers

```bash
target/release/gay-server build examples/server/share-relay --target workers --out share-relay
cd share-relay
npx wrangler r2 bucket create share-relay-blobs
npx wrangler deploy
npx wrangler secret put DISCORD_PRIVATE    # and SHARE_URL, and the others you use
```

`R2_BUCKET` is the bucket that `wrangler.toml` binds as `BLOBS`, and the two keys are an R2 API token's
that can write to it. A game's `net:` lists the bucket's host, `ACCOUNT.r2.cloudflarestorage.com`, and
a browser game also needs the bucket's CORS rules to allow `PUT` and its headers.

Behind a proxy of your own, set `trust-proxy: true` in `app.yaml`: the limit for each address needs the
players' addresses.
