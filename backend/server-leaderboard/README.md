# The leaderboard on gay-server (experimental)

`backend/ys-leaderboard`'s API and rules ([docs/leaderboard.md](../../docs/leaderboard.md))
as a [gay-server](../../docs/server.md) app: YS for every rule, and every score a row in
SQLite (`migrations/001-scores.sql`), so a score costs about the same at 10,000 rows as at
10. It passes the same 42 checks as the Cloudflare Worker:

```bash
cargo build --release -p gay-server
GAY_SERVER=target/release/gay-server LEADERBOARD_DIR=backend/server-leaderboard node backend/ys-leaderboard/dev.e2e.mjs
target/release/gay-server test backend/server-leaderboard --db
```

It also builds back into a Cloudflare Worker, with D1 holding the rows, and passes the same
checks there:

```bash
target/release/gay-server build backend/server-leaderboard --target workers   # into dist/
LEADERBOARD_DIR=backend/server-leaderboard/dist node backend/ys-leaderboard/dev.e2e.mjs
```

Run it with the Worker's settings as environment variables:

```bash
BOARDS='{"mash": {"max": 500}}' target/release/gay-server run backend/server-leaderboard
```

`games/leaderboard` works against it unchanged (port 8787). `BOARDS`, `SCORE_KEY`,
`JWT_KEY`, `JWT_ISSUER`, `JWT_AUDIENCE` and `ALLOW_ORIGIN` mean what they mean for the
Worker; the scores go to `.data/leaderboard.sqlite` (`app.yaml` `db:`, or `--db FILE`).

- A score is two transactions (`sql-batch` asks): the address's count for the minute,
  then the row (a `keep: best` board drops the player's beaten rows and inserts only when
  none is left), the trim to `rows`, and the rank.
- Login tokens are checked by the server (`verify-jwt`, the relay's own code in
  src/auth.rs), and the shared key is compared with `same-secret`, in constant time.

Measured on a 4-core container with 10,000 rows on the board (2026-12-02): a score in
about 3 ms (the Worker spike took 50 ms at that size), `GET /boards/mash?limit=10` about
17,000 a second. Scores sent at once queue on SQLite's one writer: about 400 a second.
