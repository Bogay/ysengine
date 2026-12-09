# The leaderboard Worker, in YS

GAY Engine's leaderboard template for Cloudflare Workers (API, rules and
settings: [docs/leaderboard.md](../../docs/leaderboard.md)), with the logic in
[`src/main.ys`](src/main.ys) and run on Workers by ysc, the engine's YS
runtime, compiled to wasm. Its 42 checks run under `wrangler dev`
(`dev.e2e.mjs`), and the same checks run on `backend/server-leaderboard`.

```
request ─▶ src/worker.js ─▶ handle(req env) in main.ys ─▶ {"reply" ..}  ─▶ response
                 ▲                                    └─▶ {"ask" .. "then" fn "with" data}
                 └──── does the ask, calls fn(data answer) ◀──────────┘
```

- `src/main.ys`: routes, board settings, score and name checks, login token
  claims, CORS, every answer; and `board(state msg now)`, a board's Durable
  Object as a pure function from its state and a message to a new state and
  a reply. Plain functions of plain data, as in a game.
- `src/worker.js`: the shim. It turns a request into data, calls `handle`,
  and does what the YS asks: read the body (`{"body" {"max" n}}`), check a
  JWT signature with WebCrypto (`{"jwt" ..}`), compare SCORE_KEY in constant
  time (`{"same" [a b]}`), or call a board's Durable
  Object (`{"board" ..}`), whose class keeps the board as one JSON value in
  its SQLite storage.
- `src/server.clj`: the server prelude (two lines; the game prelude is not
  loaded).
- `src/ys.js` and `wasm/`: ysc and the YS front end as a plain wasm module
  with no imports and no wasm-bindgen: JSON in, JSON out.

## Run it

```bash
cd backend/ys-leaderboard
npx wrangler dev        # build.sh builds wasm/ into ys.wasm first (cargo + wasm32 target)
```

`games/leaderboard` works against it unchanged. To run the 42 checks:

```bash
WRANGLER=path/to/wrangler node backend/ys-leaderboard/dev.e2e.mjs
```

## What it costs

- **Upload**: 605 KB gzipped (ys.wasm is 1.7 MB raw), within the free plan's
  3 MB. Built without the front end (`YS_PRECOMPILED=1 sh build.sh`), the
  module is 369 KB gzipped, but the Worker would then need main.ys compiled
  to Clojure at build time, which isn't wired up.
- **Startup**: about 21 ms to instantiate the module and compile and load
  main.ys (3 ms with precompiled Clojure), once per isolate, at startup.
- **A request**: about 50 µs of YS per call.
- **A board**: the whole board goes into and out of the YS on every score,
  so the cost grows with its size: about 0.6 ms at 100 rows, 5 ms at 1,000,
  50 ms at 10,000 (the default `rows`). Keep `rows` to about 1,000 or less
  (the free plan allows 10 ms of CPU a request). Keeping the board inside
  the runtime between calls and inserting by binary search instead of
  re-sorting, or keeping rows in SQLite, would fix it. Until then, for a
  bigger board use `backend/server-leaderboard` built for Workers
  (`gay-server build --target workers`), which keeps every score as a row in D1.
- **A runtime error**: a panic in ysc traps the wasm instance; `src/ys.js`
  then starts a new one and reloads the YS, so only that request fails.
