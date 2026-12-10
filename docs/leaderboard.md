# A leaderboard on Cloudflare

`backend/ys-leaderboard` is a small leaderboard you deploy to your own
Cloudflare account. Games talk to it with the plain [`http` effect](prelude/http.md):
a GET for the top scores and a POST to send one, JSON both ways. The engine runs
no service of its own; like [the relay](cloudflare.md), this is a template you
host yourself, and it fits the Workers free plan.

```
GET  /boards/<board>?limit=N     -> [{"name": "ann", "score": 42}, ...]   best first
POST /boards/<board>/scores      {"name": "ann", "score": 42}
                                 -> {"rank": 1, "of": 17, "kept": true}
```

- `limit` is 1 to 100 (10 when left out). Ties keep the earlier score ahead.
- `rank` is where the score now stands (1 is the top), and `of` how many scores
  the board holds. `kept` is false when the score didn't go on the board: a
  `keep = "best"` board already had a better one from that player (then `rank`
  is that score's place), or a full board had nothing worse to drop (then `rank`
  is 0).
- A refused request answers a 4xx status with `{"error": "why"}`, which the game
  sees as `http-error(in id)` (`"HTTP 422"`) and in the answer's `body`.

`games/leaderboard` is a game that uses it, and the same API is what
`scripts/mock-leaderboard.py` answers, so a game can be written against the mock
and moved to the Worker by changing its URL.

## What you need

- A Cloudflare account. SQLite-backed Durable Objects, which store the scores,
  are on the [Workers free plan](https://developers.cloudflare.com/workers/platform/pricing/).
- Node.js 18+, for wrangler (Cloudflare's CLI); `npx wrangler` fetches it.
- Rust with the wasm32 target (`rustup target add wasm32-unknown-unknown`):
  the board's logic is YS (`src/main.ys`), run by ysc compiled to wasm, and
  wrangler runs `build.sh` to build `ys.wasm` before it starts or deploys.

## Try it on your machine

```bash
cd backend/ys-leaderboard
npx wrangler dev                       # http://localhost:8787, storage in .wrangler/
gay run games/leaderboard       # in another terminal
```

`games/leaderboard` posts to `http://localhost:8787/boards/mash` (its config
`servers: {leaderboard: ...}` names the address), the address and board `wrangler dev`
serves with the shipped `wrangler.toml`. Mash space,
type a name and press enter, and the score shows on the board. Or by hand:

```bash
curl -X POST localhost:8787/boards/mash/scores -d '{"name": "ann", "score": 42}'
curl localhost:8787/boards/mash?limit=5
```

## Deploy it

```bash
cd backend/ys-leaderboard
npx wrangler login                     # once: opens the browser to sign in
npx wrangler deploy
```

It prints the Worker's address, such as `https://gay-leaderboard.<you>.workers.dev`.
Point the game there without changing it: `gay run games/leaderboard --server
leaderboard=https://gay-leaderboard.<you>.workers.dev`, or `?server.leaderboard=...` on its
web page. To make it the default, put it in `config()`, which also allows requests to it:

```yaml
defn config()::
  title: Mash
  servers: {leaderboard: 'https://gay-leaderboard.<you>.workers.dev'}
```

Rename the Worker by changing `name` in `wrangler.toml`. Keep `class_name` and the
migration tag as they are once deployed: renaming a Durable Object class needs a
[migration](https://developers.cloudflare.com/durable-objects/reference/durable-objects-migrations/).
A custom domain works as for the relay (Settings > Domains & Routes in the
dashboard).

## Boards and their rules

The `BOARDS` variable in `wrangler.toml` lists the boards the Worker takes, each
with its own rules. A board it doesn't list answers 404, unless a `"*"` entry
gives rules for every board not named, so a typo in a game's URL fails loudly
instead of opening a new board.

```toml
[vars.BOARDS.mash]          # games/leaderboard
max = 500

[vars.BOARDS.speedrun]      # times in milliseconds, lower is better
order = "low"
min = 1000
keep = "best"

[vars.BOARDS."*"]           # every other board
max = 100000
```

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
Keep `rows` to about 1,000 on the free plan: this Worker hands the whole board
to the YS on every score, which takes about 5 ms at 1,000 rows and 50 ms at
10,000, and the free plan allows 10 ms of CPU a request (see the
[README](../backend/ys-leaderboard/README.md)). For bigger boards,
use `backend/server-leaderboard` built for Workers (below), which keeps every
score as a row in D1.

Settings that make no sense (`min` over `max`, an unknown `order`) answer 500
and say why in the Worker's log (`npx wrangler tail`).

Changing a board's rules later is fine, but `order` and `keep` apply to the
scores already there as they are: switching `keep` to `"best"` doesn't merge old
duplicates until that player sends again.

## Limits

These are simple limits, not anti-cheat: anyone who can play the game can send
any score its rules allow.

- **Score range and name length** per board (above). A score out of range answers
  422, a body over 4 KB 413.
- **Rate limit.** Each board counts the scores from each address (`CF-Connecting-IP`)
  and answers 429 with `Retry-After` past `per_minute`. The count lives in the
  board's Durable Object in memory, so it is per board, and a board that goes to
  sleep forgets it. For a limit across every board, add a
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
npx wrangler secret put SCORE_KEY       # type the key when asked
```

A POST must then send `Authorization: Bearer <key>`; in the game,
`http-post("sent" url body {"Authorization" "Bearer <key>"})`. The key ships
inside the game, so anyone who digs it out can send scores. It keeps out
drive-by requests to a public URL, nothing more.

### Login tokens

The Worker can take the same signed login tokens as the relay's
[player accounts](multiplayer.md#player-accounts) (`gay token`, or a login
service of your own):

```bash
gay token keygen                  # prints ed25519-secret:... and ed25519:...
npx wrangler secret put JWT_KEY          # paste the ed25519:... (public) line
```

A POST then needs `Authorization: Bearer <login token>`. The board takes the
player's name from the token (its `name` claim) and ignores the one in the body,
and a `keep = "best"` board keeps one score per account (`sub`). `JWT_ISSUER`
and `JWT_AUDIENCE`, as variables or secrets, also require an issuer or audience.
`JWT_KEY` takes the same text as `gay serve --jwt-key`: `ed25519:` public
keys and `hs256:` shared secrets, several separated by commas. A `JWT_KEY` that
doesn't parse refuses every score (500) rather than letting everyone in. When
`JWT_KEY` is set, `SCORE_KEY` isn't used.

For `wrangler dev`, put secrets in `backend/ys-leaderboard/.dev.vars`
(`SCORE_KEY=sesame`), which wrangler reads instead (it is gitignored).

## How it is built

- **The Worker** (`src/worker.js`) is a small JavaScript shim. It hands each
  request to `handle` in `src/main.ys`, which reads the board from the path and
  checks the request against the board's rules, and does what the YS asks:
  read the body, check a login token's signature, or call the board's Durable
  Object ([README](../backend/ys-leaderboard/README.md)).
- **One Durable Object per board** (`Board`, reached with `idFromName(board)`).
  Every request for a board ends up in the same object, one at a time, so adding
  a score and working out its rank need no locks. The object keeps the board as
  one value in its SQLite storage, and `board(state msg now)` in `main.ys` gives
  the new board and the answer for each message.
- **Cost.** Each GET or POST is one Worker request and one Durable Object
  request. A game that fetches the board once per round stays far inside the
  free plan's daily requests; check the
  [current numbers](https://developers.cloudflare.com/durable-objects/platform/pricing/)
  before relying on them.

## Tests

```bash
node backend/ys-leaderboard/dev.e2e.mjs            # the Worker under wrangler dev
```

`dev.e2e.mjs` builds `ys.wasm`, starts `wrangler dev` three times (open boards,
a shared key, login tokens) and checks every rule over HTTP. It finds wrangler
through `WRANGLER=<path>`, `PATH`, or `npm i wrangler` in
`backend/ys-leaderboard`, and skips without it. `scripts/check.sh --full` runs it.

## The same board on gay-server

`backend/server-leaderboard` is the same board as a [gay-server](server.md) app, for
hosting on your own machine instead of Cloudflare: YS rules, every score a row in SQLite,
and the same 42 checks (`GAY_SERVER=target/release/gay-server
LEADERBOARD_DIR=backend/server-leaderboard node backend/ys-leaderboard/dev.e2e.mjs`; its
[README](../backend/server-leaderboard/README.md)). `gay-server build
backend/server-leaderboard --target workers` makes it a Worker again, with D1 for the rows,
and it passes the same checks there (`LEADERBOARD_DIR=backend/server-leaderboard/dist node
backend/ys-leaderboard/dev.e2e.mjs`).

## Later

Daily seeds and fetched content (often a static JSON file is enough), crash
report upload and cloud saves are left for when a game needs them
([issue #242](https://github.com/Bogay/ysengine/issues/242)).
