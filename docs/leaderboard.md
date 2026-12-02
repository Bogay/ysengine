# A leaderboard on Cloudflare

`backend/leaderboard` is a small leaderboard you deploy to your own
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

The Worker is plain JavaScript (`src/index.js` and `src/rules.js`), so there is
no build step and nothing to install besides wrangler.

## Try it on your machine

```bash
cd backend/leaderboard
npx wrangler dev                       # http://localhost:8787, storage in .wrangler/
gay-engine run games/leaderboard       # in another terminal
```

`games/leaderboard` posts to `http://localhost:8787/boards/mash`, the address
and board `wrangler dev` serves with the shipped `wrangler.toml`. Mash space,
type a name and press enter, and the score shows on the board. Or by hand:

```bash
curl -X POST localhost:8787/boards/mash/scores -d '{"name": "ann", "score": 42}'
curl localhost:8787/boards/mash?limit=5
```

## Deploy it

```bash
cd backend/leaderboard
npx wrangler login                     # once: opens the browser to sign in
npx wrangler deploy
```

It prints the Worker's address, such as `https://gay-leaderboard.<you>.workers.dev`.
In the game, point the URL there and allow the host in `config()`:

```yaml
BOARD =: 'https://gay-leaderboard.<you>.workers.dev/boards/mash'

defn config()::
  title: Mash
  http: [gay-leaderboard.<you>.workers.dev]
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
[player accounts](multiplayer.md#player-accounts) (`gay-engine token`, or a login
service of your own):

```bash
gay-engine token keygen                  # prints ed25519-secret:... and ed25519:...
npx wrangler secret put JWT_KEY          # paste the ed25519:... (public) line
```

A POST then needs `Authorization: Bearer <login token>`. The board takes the
player's name from the token (its `name` claim) and ignores the one in the body,
and a `keep = "best"` board keeps one score per account (`sub`). `JWT_ISSUER`
and `JWT_AUDIENCE`, as variables or secrets, also require an issuer or audience.
`JWT_KEY` takes the same text as `gay-engine serve --jwt-key`: `ed25519:` public
keys and `hs256:` shared secrets, several separated by commas. A `JWT_KEY` that
doesn't parse refuses every score (500) rather than letting everyone in. When
`JWT_KEY` is set, `SCORE_KEY` isn't used.

For `wrangler dev`, put secrets in `backend/leaderboard/.dev.vars`
(`SCORE_KEY=sesame`), which wrangler reads instead (it is gitignored).

## How it is built

- **The Worker** (`src/index.js`) reads the board from the path, checks the
  request against the board's rules (`src/rules.js`), and calls the board's
  Durable Object.
- **One Durable Object per board** (`Board`, reached with `idFromName(board)`).
  Every request for a board ends up in the same object, one at a time, so adding
  a score and working out its rank need no locks. The scores are a table in the
  object's SQLite storage, indexed by score, so the top N is one query.
- **Cost.** Each GET or POST is one Worker request and one Durable Object
  request. A game that fetches the board once per round stays far inside the
  free plan's daily requests; check the
  [current numbers](https://developers.cloudflare.com/durable-objects/platform/pricing/)
  before relying on them.

## Tests

```bash
node --test backend/leaderboard/rules.test.mjs     # the rules, no wrangler needed
node backend/leaderboard/dev.e2e.mjs               # the Worker under wrangler dev
```

`dev.e2e.mjs` starts `wrangler dev` three times (open boards, a shared key,
login tokens) and checks every rule over HTTP. It finds wrangler through
`WRANGLER=<path>`, `PATH`, or `npm i wrangler` in `backend/leaderboard`, and
skips without it. `scripts/check.sh` runs the first always and the second with
`--full`.

## The same board in YS (experimental)

`backend/ys-leaderboard` is this Worker with its logic written in YS and run
by ysc compiled to wasm: the same API and settings, and the same checks
(`LEADERBOARD_DIR=backend/ys-leaderboard node backend/leaderboard/dev.e2e.mjs`).
It is an experiment; its [README](../backend/ys-leaderboard/README.md) says
what it costs.

`backend/server-leaderboard` is the same board as a [gay-server](server.md) app, for
hosting on your own machine instead of Cloudflare: YS rules, every score a row in SQLite,
and the same 42 checks (`GAY_SERVER=target/release/gay-server
LEADERBOARD_DIR=backend/server-leaderboard node backend/leaderboard/dev.e2e.mjs`; its
[README](../backend/server-leaderboard/README.md)). `gay-server build
backend/server-leaderboard --target workers` makes it a Worker again, with D1 for the rows,
and it passes the same checks there (`LEADERBOARD_DIR=backend/server-leaderboard/dist node
backend/leaderboard/dev.e2e.mjs`).

## Later

Daily seeds and fetched content (often a static JSON file is enough), crash
report upload and cloud saves are left for when a game needs them
([issue #242](https://github.com/Bogay/ysengine/issues/242)).
