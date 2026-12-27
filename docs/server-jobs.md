# Background jobs

A **job** is work a [gay-server](server.md) app does apart from any request: checking a score by
playing its replay, sending a batch of messages, tidying up a large table. An app wants one when
the work may take longer than a request, has to be tried again when it fails, or must still happen
after a restart. For a small thing that may be lost, `later` ([server.md](server.md)) is enough.

Jobs are kept in the app's own database, so there is no queue to install.

```yaml
# app.yaml
jobs:
  check-score: {tries: 5}
```

```yaml
!ys-0
routes =::
- [POST, /scores, send-score]
- [GET, /scores/:id, look]

# Answer at once, with the id to ask about.
defn send-score(req):
  ask job('check-score' req.body):
    fn(added): json(202 added)

defn look(req):
  ask job-get(req.params.id): \(json(_))

# The job: main.ys defines a function of the same name.
defn check-score(event):
  ask fetch('https://replay.example.com/check' {'method' 'POST' 'body' event.args}):
    fn(res):
      cond:
        not(res.ok): job-retry('the replay service is down')
        not(res.body.fair): job-fail('the replay gives another score')
        else:
          job-done: res.body.score
            [['INSERT INTO scores (player, score) VALUES (?, ?)' event.args.player res.body.score]]
```

## Using it

1. List the job in app.yaml `jobs:`, by the name of its function in main.ys. `{}` (or nothing)
   takes every default. An app whose main.ys lacks the function doesn't load.
2. Start it with the ask `job(name args)` from a handler, `scheduled` or another job.
3. End the function with `job-done`, `job-fail` or `job-retry`. A function that ends with anything
   else counts as a failed try, so a forgotten ending is seen.

The function gets `event`, with `id`, `name`, `args`, `now`, `try` (1 the first time), `env` and
`secrets`. It asks as a handler does (storage, `fetch`, `sleep`).

## Failing and trying again

A try fails when the function throws, ends with `job-retry(why)`, runs past `deadline-ms`, or
stops with its server. The job then waits `retry-ms` and runs again; the wait doubles each time, up
to an hour, with up to a fifth more at random so that jobs which failed together don't all come
back together. After `tries` failures the job is `failed`. `job-fail(why)` ends it at once.

A job runs **at least once**: after a crash it runs again, though its first run may have done half
its work. Two things keep that from counting twice:

- The statements given to `job-done(result statements)` go into the database in one transaction
  with the job's end. They happen once, or not at all.
- For work outside the database, send `event.id` along so the other side can tell a repeat (many
  APIs take an idempotency key).

## Adding a job together with data

`job(..)` may stand among the statements of a `sql-batch` or a `job-done`. The job is there only
if the other statements went in too:

```yaml
defn buy(req):
  order =: vector('INSERT INTO orders (id, item) VALUES (?, ?)' req.body.id req.body.item)
  ask sql-batch(vector(order job('send-receipt' req.body.id))):
    fn(res): json(if(res.ok 201 409) hash-map('ok' res.ok))
```

A `key` keeps one job from being started twice: while a job of the same name and key isn't over,
`job` answers with that one's id and `"new" false`.

```yaml
defn rebuild(req):
  ask job('build-ranking' nil {'key' 'ranking' 'in-ms' 5000}): \(json(202 _))
```

## A function for the end

`done:` names a function that is called when the work is over, however it ended. It checks a result
and writes it in one place, or tells somebody that a job failed for good.

```yaml
# app.yaml
jobs:
  check-score: {done: score-checked}
```

```yaml
defn score-checked(event):
  if event.outcome == 'ok':
    job-done: event.result
      [['UPDATE scores SET checked = 1 WHERE id = ?' event.args.id]]
    job-done: nil
      [['DELETE FROM scores WHERE id = ?' event.args.id]]
```

- `event` has `outcome` (`"ok"`, `"failed"` or `"cancelled"`), `result` and `error` beside the rest.
- The job is `finishing` until this function ends. It has `tries` tries of its own, so an error in
  it doesn't run the work again.
- When the outcome is `"ok"`, `job-fail(why)` refuses the result and the job is `failed`, and
  `job-retry(why)` has the work done again, which counts as a failed try of the work.
- After `"failed"` or `"cancelled"` the job keeps that state whatever the function returns.

## Functions

| Function | What it does |
|---|---|
| `job(name args opts={})` | Adds a job. `args` is any data, up to 64 KB as JSON: keep bigger data in a blob or a table and pass its key. `opts`: `"key"`, and `"in-ms"` (not before that many ms, up to a year). It answers `{"ok" true "id" "new"}`. |
| `job-get(id)` | Answers `{"ok" true "id" "name" "state" "progress" "note" "result" "error" "tries" "created" "updated"}`, or `{"ok" false "missing" true}`. `state` is `waiting`, `running`, `finishing`, `done`, `failed` or `cancelled`. |
| `job-cancel(id)` | Calls a job off. It answers `{"ok" true "cancelled" true}`, with `false` when its work was over already. A run in progress stops within 20 seconds, and nothing it ends with is written. |
| `job-progress(p note=nil)` | Inside a job, says how far it has come (0 to 1) and a short text, which `job-get` shows. |
| `job-done(result=nil statements=[])` | Ends a job well, with a result (up to 64 KB as JSON) and statements as `sql-batch` takes them. When a statement fails, none goes in and the try has failed. |
| `job-fail(why)` | Ends a job as failed, with no more tries. |
| `job-retry(why)` | Counts a failed try, and tries again later. |

An id is random, so knowing one job's id doesn't give another's. `job-get` doesn't check who asks:
when a job's result is private, keep the owner in a table and check it first. `error` is the
whole message, with the place in `main.ys` when the function threw, so send players a text of your own.

## Keys

Each job under app.yaml `jobs:` takes these:

| Key | Default | Meaning |
|---|---|---|
| `done` | none | The function called when the work is over. |
| `deadline-ms` | 300000 | How long one run may take, asks included, up to 24 hours. |
| `tries` | 5 | Failures before the job is `failed` (1 to 100). |
| `retry-ms` | 10000 | The wait after the first failure. |

And these are under `limits:`:

| Key | Default | Meaning |
|---|---|---|
| `jobs-at-once` | 0 | Jobs running at the same time; 0 is as many as there are isolates. |
| `job-asks` | 1000 | Asks in one run of a job. |

`limits.cpu-ms` and `limits.memory-mb` hold for each call into YS, as in a handler, so split long
computing with asks between the parts.

## Looking after jobs

```bash
gay-server jobs my-app               # the ones waiting, running, finishing or failed
gay-server jobs my-app retry ID      # run a failed or cancelled job again
gay-server jobs my-app cancel ID
```

These work on the database, while the server runs or not. Each run has a line in the log
(`job check-score done 41.2 ms (id .., attempt 1)`, or an object with `--log json`). The metrics have
`gay_server_jobs` (how many are in each state), `gay_server_job_wait_seconds` (how long the first
waiting job has been due, which tells when the server falls behind), `gay_server_job_runs_total` and
`gay_server_job_seconds_total`. The first two are counted every 10 seconds.

- **Stopping:** on SIGTERM the server starts no more jobs and gives the running ones
  `limits.drain-ms`. What isn't over goes back to waiting, and that doesn't count as a failure.
- **Crashing:** a running job says every 20 seconds that it is alive. When it has been silent for a
  minute it counts as a failed try, so after a crash a job that was running starts again about a
  minute later.
- **Tidying:** a `done` job stays for 7 days, and a `failed` or `cancelled` one for 30.

## On Cloudflare Workers

The same app runs its jobs as a [Worker](server.md#on-cloudflare-workers). The jobs are in the D1
database, and a [Cloudflare queue](https://developers.cloudflare.com/queues/) wakes the Worker when
there is one to run. Make the queue once; `build` writes the rest into a new `wrangler.toml`:

```bash
gay-server build my-app --target workers
cd my-app/dist                                # or the --out folder
npx wrangler queues create my-app-jobs        # the name in wrangler.toml, <the Worker's name>-jobs
npx wrangler deploy
```

A message in the queue holds nothing but "look for a job", so one that comes twice finds none, and
the database alone says what has run. A Cron Trigger each minute (`* * * * *`) looks after what no
message brings: a job whose message was lost, or whose run went away. It calls `scheduled` in main.ys
only when app.yaml `cron` has that schedule too.

These things differ from `gay-server run`:

| | gay-server | Worker |
|---|---|---|
| `deadline-ms` | up to 24 hours | up to 14 minutes (840000); `build` refuses more |
| computing | `limits.cpu-ms` for each call into YS | 30 seconds of CPU time for a whole run, or up to 5 minutes on the Paid plan (`[limits] cpu_ms` in `wrangler.toml`). A run says that it is alive only while it waits for an ask, so one that computes for more than about 40 seconds without an ask counts as gone and is tried again |
| `jobs-at-once` | 0: as many as there are isolates | the queue's `max_concurrency`, up to 250; 0: Cloudflare decides |
| starting | at once | when the queue delivers, after a moment; a job whose message was lost, or that is due more than a day later, within a minute of its time |
| a run that went away | starts again about a minute later | within two minutes |

`gay-server jobs` reads a SQLite file, so on Cloudflare ask D1 instead. The second command runs a
failed job again within a minute:

```bash
npx wrangler d1 execute my-app --remote --command "SELECT id, name, state, tries, error FROM _jobs WHERE state != 'done' ORDER BY n DESC LIMIT 50"
npx wrangler d1 execute my-app --remote --command "UPDATE _jobs SET state = 'waiting', outcome = NULL, error = NULL, tries = 0, done_tries = 0, run_at = 0 WHERE id = 'ID' AND state = 'failed'"
```

A `wrangler.toml` from before the app had jobs needs the queue's binding (`JOBS`), its consumer and the
cron added by hand: `build` says which is missing, and a build into a new folder shows the lines.

## Testing a job

A test in `test/*.yaml` has `job:` in place of `request:`. With `outcome` it calls the `done:` function:

```yaml
- name: a fair score is stored
  job: {name: check-score, args: {player: ann, score: 7}}
  answers:
  - answer: {ok: true, body: {fair: true, score: 7}}
  reply:
    job: done
    result: 7
    sql: [{query: 'INSERT INTO scores (player, score) VALUES (?, ?)', args: [ann, 7]}]

- name: a refused score is deleted
  job: {name: check-score, args: {id: 3}, outcome: failed, error: no}
  reply: {job: done}
```

`job` takes `name`, `args`, `try`, `outcome`, `result` and `error`; `reply` has `job` (`done`, `fail`
or `retry`), `result`, `sql` and `error`.

## Cost

A job costs about three small writes to the database (added, taken, ended), and a look at an index
once a second while nothing is due. A job added by the server itself starts at once; one added by
another process, such as `gay-server jobs`, starts within a second.

On Cloudflare a job is also a message through the queue and a Worker invocation, one more of each for
every new try and for a `done:` function, and looking after jobs is an invocation each minute.

## Limits

- Jobs run on the server's own isolates, or in the Worker. There are no worker machines, priorities or separate queues.
- Jobs start in the order they come due, but several run at once, so they don't end in order.
- How long finished jobs are kept can't be set.

## Tests

`crates/gay-server/tests/jobs.rs` runs jobs on a real server: retries, deadlines, `done:`, keys, a
graceful stop and a crash. The states themselves are tested in
`crates/gay-server-core/src/jobs.rs`. `crates/gay-server/workers/e2e.mjs` runs the same jobs on
gay-server and, with wrangler, on the Worker.
