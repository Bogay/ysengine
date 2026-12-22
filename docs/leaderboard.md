# A leaderboard

`examples/server/server-leaderboard` is a small leaderboard you host yourself: a
[gay-server](server.md) app that runs on your own machine, or on your own
Cloudflare account built as a Worker. Games talk to it with the plain [`http` effect](prelude/http.md):
a GET for the top scores and a POST to send one, JSON both ways. The engine runs
no service of its own; like [the relay](cloudflare.md), this is a template you
host yourself. Every score is a row in SQLite (D1 on Workers), so a score
costs about the same at 10,000 rows as at 10, and it fits the Workers free plan.

```text
GET  /boards/<board>?limit=N     -> [{"name": "ann", "score": 42}, ...]   best first
POST /boards/<board>/scores      {"name": "ann", "score": 42}
                                 -> {"rank": 1, "of": 17, "kept": true}
```

- `limit` is 1 to 100 (10 when left out). Ties keep the earlier score ahead.
- `rank` is where the score now stands (1 is the top), and `of` how many scores
  the board holds. `kept` is false when the score didn't go on the board: a
  `"keep": "best"` board already had a better one from that player (then `rank`
  is that score's place), or a full board had nothing worse to drop (then `rank`
  is 0).
- A refused request answers a 4xx status with `{"error": "why"}`, which the game
  sees as `http-error(in id)` (`"HTTP 422"`) and in the answer's `body`.

`examples/games/leaderboard` is a game that uses it, and the same API is what
`scripts/mock-leaderboard.py` answers, so a game can be written against the mock
and moved to the real one by changing its URL. The project website runs one
for `examples/games/leaderboard` (its Servers page).

## Try it on your machine

```bash
cargo build --release -p gay-server
BOARDS='{"mash": {"max": 500}}' target/release/gay-server run examples/server/server-leaderboard
gay run examples/games/leaderboard       # in another terminal
```

`examples/games/leaderboard` posts to `http://localhost:8787/boards/mash` (its config
`servers: {leaderboard: ...}` names the address), the port in the app's `app.yaml`.
Mash space, type a name and press enter, and the score shows on the board. Or by hand:

```bash
curl -X POST localhost:8787/boards/mash/scores -d '{"name": "ann", "score": 42}'
curl localhost:8787/boards/mash?limit=5
```

The scores go to `examples/server/server-leaderboard/.data/leaderboard.sqlite` (`--db FILE`
for another). For hosting it on a machine of your own, see
[In production](server.md#in-production).

## Deploy it to Cloudflare

You need a Cloudflare account (the Workers free plan is enough), Node.js 18+ for
wrangler, and Rust with the wasm32 target (`rustup target add wasm32-unknown-unknown`).

```bash
target/release/gay-server build examples/server/server-leaderboard --target workers   # into dist/
cd examples/server/server-leaderboard/dist
npx wrangler login                     # once: opens the browser to sign in
npx wrangler deploy
```

The scores go to the D1 database bound as `DB`: make it once with `npx wrangler d1 create
server-leaderboard` and put its id in `dist/wrangler.toml`, or delete the `database_id` line and
wrangler 4.45 or later makes it on the first deploy ([On Cloudflare
Workers](server.md#on-cloudflare-workers) has the details). Set the boards as a variable, in
`wrangler.toml`'s `[vars]` or with `--var 'BOARDS:{"mash": {"max": 500}}'`, and keys with `npx
wrangler secret put`. `scripts/website-servers.sh` deploys it this way for the project website.

It prints the Worker's address, such as `https://server-leaderboard.<you>.workers.dev`.
Point the game there without changing it: `gay run examples/games/leaderboard --server
leaderboard=https://server-leaderboard.<you>.workers.dev`, or `?server.leaderboard=...` on its
web page. To make it the default, put it in `config()`, which also allows requests to it:

```yaml
defn config()::
  title: Mash
  servers: {leaderboard: 'https://server-leaderboard.<you>.workers.dev'}
```

Rename the Worker by changing `name` in `wrangler.toml`. A custom domain works as
for the relay (Settings > Domains & Routes in the dashboard).

## Boards and their rules

The `BOARDS` variable (JSON, an environment variable on gay-server and a
variable in `wrangler.toml` on Workers) lists the boards the app takes, each
with its own rules. A board it doesn't list answers 404, unless a `"*"` entry
gives rules for every board not named, so a typo in a game's URL fails loudly
instead of opening a new board.

```json
{
  "mash": {"max": 500},
  "speedrun": {"order": "low", "min": 1000, "keep": "best"},
  "*": {"max": 100000}
}
```

Here `mash` is `examples/games/leaderboard`'s board, `speedrun` takes times in milliseconds
(lower is better), and `"*"` gives the rules for every other board.

| Setting | Default | Meaning |
|---|---|---|
| `min`, `max` | 0, 1000000000 | the scores it takes; scores are whole numbers (send times in milliseconds) |
| `order` | `"high"` | `"high"`: bigger is better; `"low"`: smaller is better |
| `keep` | `"all"` | `"all"`: every score; `"best"`: only each player's best |
| `name_max` | 16 | the longest name, in characters |
| `rows` | 10000 | the most scores kept; past it, the worst go |
| `per_minute` | 10 | scores one address may send to the board in a minute (0 closes the board to new scores) |

A player is their name, or their account with login tokens (below). Names lose
control characters and the invisible ones that let one name pose as another.

Settings that make no sense (`min` over `max`, an unknown `order`) answer 500
and say why in the server's log (`npx wrangler tail` on Workers).

Changing a board's rules later is fine, but `order` and `keep` apply to the
scores already there as they are: switching `keep` to `"best"` doesn't merge old
duplicates until that player sends again.

## Limits

These are simple limits, not anti-cheat: anyone who can play the game can send
any score its rules allow.

- **Score range and name length** per board (above). A score out of range answers
  422, a body over 4 KB 413.
- **Rate limit.** Each board counts the scores from each address (the request's
  `ip`: `CF-Connecting-IP` on Workers) in the database and answers 429 with
  `Retry-After` past `per_minute`. The count is per board. On Workers, for a limit
  across every board, add a
  [rate limiting rule](https://developers.cloudflare.com/waf/rate-limiting-rules/)
  for the Worker's route in the dashboard (Security, WAF).
- **Board size** (`rows`), so storage can't grow without end.
- **CORS.** Every answer allows the origin in `ALLOW_ORIGIN` (`"*"` by default) to
  read it, which browser builds need ([In the browser](prelude/http.md#in-the-browser)).
  Set it to your game's page, such as `https://mash.pages.dev`, to keep other
  pages from calling the board from their players' browsers. That doesn't stop
  scripts, which ignore CORS.

## Who may send scores

Reading a board is always open. Sending a score is open too, unless one of these
is set:

### A shared key

```bash
npx wrangler secret put SCORE_KEY       # on Workers: type the key when asked
```

On gay-server, set `SCORE_KEY` in the environment.

A POST must then send `Authorization: Bearer <key>`; in the game,
`http-post("sent" url body {"Authorization" "Bearer <key>"})`. The key ships
inside the game, so anyone who digs it out can send scores. It keeps out
drive-by requests to a public URL, nothing more.

### Login tokens

The board can take the same signed login tokens as the relay's
[player accounts](multiplayer.md#player-accounts) (`gay token`, or a login
service of your own):

```bash
gay token keygen                  # prints ed25519-secret:... and ed25519:...
npx wrangler secret put JWT_KEY          # on Workers: paste the ed25519:... (public) line
```

A POST then needs `Authorization: Bearer <login token>`. The board takes the
player's name from the token (its `name` claim) and ignores the one in the body,
and a `"keep": "best"` board keeps one score per account (`sub`). `JWT_ISSUER`
and `JWT_AUDIENCE`, as variables or secrets, also require an issuer or audience.
`JWT_KEY` takes the same text as the relay's `JWT_KEY`: `ed25519:` public
keys and `hs256:` shared secrets, several separated by commas. A `JWT_KEY` that
doesn't parse refuses every score (500) rather than letting everyone in. When
`JWT_KEY` is set, `SCORE_KEY` isn't used.

For `wrangler dev`, put secrets in `dist/.dev.vars` (`SCORE_KEY=sesame`), which
wrangler reads instead.

## How it is built

- **The rules** are YS in `main.ys`: the board's settings, score and name checks,
  login token claims and CORS.
- **A score** is two transactions (`sql-batch` asks): the address's count for the
  minute, then the row (a `keep: best` board drops the player's beaten rows and
  inserts only when none is left), the trim to `rows`, and the rank
  ([README](../examples/server/server-leaderboard/README.md)).
- **Cost on Workers.** Each GET or POST is one Worker request and a few D1 queries.
  A game that fetches the board once per round stays far inside the free plan's
  daily requests; check the
  [current numbers](https://developers.cloudflare.com/workers/platform/pricing/)
  before relying on them.

## Tests

```bash
target/release/gay-server test examples/server/server-leaderboard --db   # its test/ files
node tests/server/server-leaderboard.e2e.mjs                         # the 42 checks over HTTP
```

`e2e.mjs` starts the app on gay-server three times (open boards, a shared key,
login tokens) and checks every rule over HTTP; `cargo xtask check` runs it. With
`WRANGLER=<path>` it runs the build in `dist/` under `wrangler dev` instead, and
`cargo xtask check --full` does that when it finds wrangler.

## Later

Daily seeds and fetched content (often a static JSON file is enough), crash
report upload and cloud saves are left for when a game needs them
([issue #242](https://github.com/Bogay/ysengine/issues/242)).
